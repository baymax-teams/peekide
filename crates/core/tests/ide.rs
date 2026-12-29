//! 从其他 IDE 导入：扫描、预览、带入 SDK、Maven 设置与运行配置。
mod common;
use common::*;
use serde_json::{json, Value};
use slimstudio_core::modules::ide::Override;
use std::path::Path;

fn put(d: &Path, p: &str, t: &str) {
    let f = p.split('/').fold(d.to_path_buf(), |a, s| a.join(s));
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(f, t).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_comes_with_its_settings() {
    let env = TestEnv::new().await;
    let r = env.repo("商城 shop");
    r.commit("pom.xml", "<project><artifactId>shop</artifactId></project>", "a");
    let d = env.root_dir();
    let slash = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let exe = |n: &str| format!("{n}{}", std::env::consts::EXE_SUFFIX);
    for f in ["bin/java", "bin/javac"] {
        put(&d, &format!("jdk/{}", exe(f)), "");
    }
    put(&d, "jdk/release", "IMPLEMENTOR=\"T\"\nJAVA_VERSION=\"17.0.9\"\n");
    put(&d, "m2/settings.xml", "<settings><profiles><profile><id>inner</id></profile></profiles></settings>");
    std::fs::create_dir_all(d.join("m2/repo")).unwrap();
    let options = "ide/IntelliJIdea2026.1/options";
    put(&d, &format!("{options}/jdk.table.xml"), &format!(r#"<application><component name="ProjectJdkTable"><jdk version="2"><name value="17" /><type value="JavaSDK" /><homePath value="{}" /></jdk></component></application>"#, slash(&d.join("jdk"))));
    put(&d, &format!("{options}/recentProjects.xml"), &format!(r#"<application><component name="RecentProjectsManager"><option name="additionalInfo"><map><entry key="{}"><value><RecentProjectMetaInfo><option name="activationTimestamp" value="7" /></RecentProjectMetaInfo></value></entry></map></option></component></application>"#, slash(&r.path)));
    put(&r.path, ".idea/misc.xml", r#"<project><component name="ProjectRootManager" project-jdk-name="17" project-jdk-type="JavaSDK" /></project>"#);
    put(&r.path, ".idea/workspace.xml", &format!(r#"<project><component name="MavenImportPreferences"><MavenGeneralSettings><option name="localRepository" value="{0}/m2/repo" /><option name="userSettingsFile" value="{0}/m2/settings.xml" /></MavenGeneralSettings></component>
      <component name="RunManager" selected="Node.js.后端">
        <configuration name="tmp" type="Application" temporary="true"><option name="MAIN_CLASS_NAME" value="a.T" /></configuration>
        <configuration name="打包" type="MavenRunConfiguration"><option name="goals"><list><option value="package" /></list></option></configuration>
        <configuration name="后端" type="SpringBootApplicationConfigurationType"><option name="SPRING_BOOT_MAIN_CLASS" value="a.App" /><method v="2"><option name="Make" enabled="true" /></method></configuration>
        <configuration name="远程" type="Remote" /></component></project>"#, slash(&d)));
    *env.eng.state.get::<Override>().0.write() = Some(d.join("ide"));

    let list = env.ok("ide.projects", json!({})).await;
    assert_eq!((list.as_array().unwrap().len(), &list[0]["ide"], &list[0]["exists"], &list[0]["opened"]), (1, &json!("IDEA 2026.1"), &json!(true), &json!(7)));
    let id = env.ok("project.open", json!({"path": list[0]["path"]})).await["id"].clone();

    // 预览不动任何东西。
    let s = env.ok("ide.setup", json!({"project": id})).await;
    let names = |v: &Value| v.as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!((names(&s["items"]), names(&s["unsupported"])), (vec!["tmp".into(), "打包".into(), "后端".into()], vec!["远程".into()]));
    assert_eq!(env.ok("run.list", json!({"project": id})).await["configs"], json!([]));
    assert_eq!(env.ok("maven.files", json!({"project": id})).await, json!({}));

    // 临时的默认不带；与自己已有的同名的不动。
    env.ok("run.save", json!({"project": id, "shared": false, "config": {"name": "打包", "type": "shell", "command": "own"}})).await;
    let done = env.ok("ide.import", json!({"project": id})).await;
    assert_eq!((&done["configs"], &done["sdks"][0]["version"], &done["missing"]), (&json!(1), &json!("17.0.9"), &json!([])));
    assert!(done["maven"]["settings"].as_str().unwrap().ends_with("settings.xml") && done["maven"]["localRepository"].as_str().unwrap().ends_with("repo"));
    let configs = env.ok("run.list", json!({"project": id})).await["configs"].clone();
    let find = |n: &str| configs.as_array().unwrap().iter().find(|c| c["name"] == n).cloned();
    assert_eq!(find("打包").unwrap()["command"], "own");
    assert_eq!(done["selected"], "后端");
    assert!(find("tmp").is_none());
    let sdk = env.ok("sdk.project", json!({"project": id})).await;
    assert!(sdk["choices"]["java"].as_str().unwrap().ends_with("jdk"), "{sdk}");
    // Maven 面板跟着用这份 settings。
    assert_eq!(env.ok("maven.projects", json!({"project": id})).await["profiles"], json!(["inner"]));

    // 再导入一次：没有新的东西，也不会覆盖用户后来改过的。
    env.ok("maven.setFiles", json!({"project": id, "files": {"settings": "  ", "localRepository": "/mine"}})).await;
    let again = env.ok("ide.import", json!({"project": id, "names": ["tmp", "后端"]})).await;
    assert_eq!((&again["configs"], &again["sdks"]), (&json!(1), &json!([])));
    let files = env.ok("maven.files", json!({"project": id})).await;
    assert!(files["localRepository"] == "/mine" && files["settings"].as_str().unwrap().ends_with("settings.xml"));
    // 对方的文件一个字也没有动。
    assert!(r.read(".idea/misc.xml").contains("project-jdk-name=\"17\""));
}

/// 2019 年及更早的版本：目录名前面有点号，配置在下一层的 `config` 里，最近项目只有一份路径清单。
#[tokio::test(flavor = "multi_thread")]
async fn old_versions_keep_their_settings_elsewhere() {
    let env = TestEnv::new().await;
    let d = env.root_dir();
    let r = env.repo("legacy");
    r.commit("a.txt", "a", "a");
    let slash = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let exe = |n: &str| format!("{n}{}", std::env::consts::EXE_SUFFIX);
    for f in ["bin/java", "bin/javac"] {
        put(&d, &format!("jdk8/{}", exe(f)), "");
    }
    let options = "home/.IntelliJIdea2018.2/config/options";
    put(&d, &format!("{options}/recentProjects.xml"), &format!(r#"<application><component name="RecentProjectsManager"><option name="recentPaths"><list><option value="{}" /></list></option><option name="pid" value="1" /></component></application>"#, slash(&r.path)));
    put(&d, &format!("{options}/jdk.table.xml"), &format!(r#"<application><component name="ProjectJdkTable"><jdk version="2"><name value="1.8" /><type value="JavaSDK" /><homePath value="{}" /></jdk></component></application>"#, slash(&d.join("jdk8"))));
    put(&r.path, ".idea/misc.xml", r#"<project><component name="ProjectRootManager" project-jdk-name="1.8" project-jdk-type="JavaSDK" /></project>"#);
    *env.eng.state.get::<Override>().0.write() = Some(d.join("home"));
    let list = env.ok("ide.projects", json!({})).await;
    assert_eq!((list.as_array().unwrap().len(), &list[0]["ide"], &list[0]["name"], &list[0]["opened"]), (1, &json!("IDEA 2018.2"), &json!("legacy"), &json!(0)));
    let id = env.ok("project.open", json!({"path": r.path})).await["id"].clone();
    let sdks = env.ok("ide.setup", json!({"project": id})).await["sdks"].clone();
    assert!(sdks[0]["name"] == "1.8" && sdks[0]["home"].as_str().unwrap().ends_with("jdk8"), "{sdks}");
}
