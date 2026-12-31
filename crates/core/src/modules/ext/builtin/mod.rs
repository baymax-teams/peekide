//! 随应用自带的扩展。写成清单，不写成代码：以后开放安装时，挪出去就是一个扩展。
pub struct Files {
    pub manifest: &'static str,
    pub icons: &'static [(&'static str, &'static str)],
}

pub const ALL: [Files; 1] = [Files {
    manifest: include_str!("flutter/extension.json"),
    icons: &[("icons/flutter.svg", include_str!("flutter/icons/flutter.svg")), ("icons/dart.svg", include_str!("flutter/icons/dart.svg"))],
}];
