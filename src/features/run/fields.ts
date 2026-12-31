/** 各类型运行配置的表单描述。字段名与后端 `modules/run/config.rs` 一致。 */
import type { RunConfig, RunType, SdkKind } from '@/api/contract';
import { tr } from '@/i18n';
import { declaredRun, extText } from '@/state/extensions';
import { isKnown } from './text';

export type FieldKind =
  | 'text' | 'number' | 'check' | 'select'
  /** 参数数组，按命令行写法编辑。 */
  | 'args'
  /** 字符串数组，以空格或逗号分隔。 */
  | 'words'
  /** 多行命令。 */
  | 'script'
  | 'file' | 'dir'
  /** 选项要运行一条命令才知道，也可以自己写。 */
  | 'choice'
  | 'sdk' | 'env' | 'mainClass' | 'module' | 'npmScript' | 'configs' | 'steps';

export interface FieldDef {
  key: string;
  label: string;
  kind: FieldKind;
  /** 收在“更多选项”里；有值时自动展开。 */
  more?: boolean;
  placeholder?: string;
  comment?: string;
  sdk?: SdkKind;
  options?: { value: string; label: string }[];
  /** 勾选框缺省就是勾上的。 */
  on?: boolean;
  required?: boolean;
}

export interface Section {
  title?: string;
  fields: FieldDef[];
}

const args = (): FieldDef => ({ key: 'args', kind: 'args', label: tr('Program arguments:', '程序参数：') });
const vmArgs = (): FieldDef => ({ key: 'vmArgs', kind: 'args', label: tr('VM options:', '虚拟机选项：'), placeholder: '-Xmx1g -Dkey=value' });
const sdk = (kind: SdkKind, label: string, key = 'sdk', more = false): FieldDef => ({ key, kind: 'sdk', sdk: kind, label, more });
const utf8 = (): FieldDef => ({ key: 'utf8', kind: 'check', on: true, more: true, label: tr('Print output in UTF-8', '以 UTF-8 输出'), comment: tr('Adds -Dfile.encoding=UTF-8. Turn off for programs that rely on the system encoding', '加上 -Dfile.encoding=UTF-8。依赖系统编码的老程序可以关掉') });

function own(t: RunType): FieldDef[] {
  switch (t) {
    case 'java':
      return [
        { key: 'mainClass', kind: 'mainClass', label: tr('Main class:', '主类：'), placeholder: 'com.example.Application', required: true },
        { key: 'module', kind: 'module', label: tr('Module:', '模块：'), comment: tr('Decides the class path. Leave empty to find it by the main class', '决定 classpath；留空时按主类自动查找') },
        sdk('java', 'JDK：'),
        vmArgs(), args(),
        { key: 'profiles', kind: 'words', label: tr('Spring profiles:', 'Spring Profile：'), placeholder: 'dev, local', comment: tr('Maven profiles are chosen in the Maven window; the build before launch uses them', 'Maven 的 Profile 在“Maven”窗口里勾选，启动前的编译会带上') },
        { key: 'build', kind: 'check', on: true, more: true, label: tr('Build before launch', '启动前编译'), comment: tr('Skipped automatically when sources have not changed', '源码没有改动时会自动跳过') },
        utf8(),
        { key: 'includeProvided', kind: 'check', more: true, label: tr('Include “provided” dependencies', '包含 provided 范围的依赖') },
      ];
    case 'jar': return [{ key: 'jar', kind: 'file', label: tr('Path to JAR:', 'JAR 路径：'), required: true }, sdk('java', 'JDK：'), vmArgs(), args(), utf8()];
    case 'maven':
      return [
        { key: 'goals', kind: 'args', label: tr('Goals:', '目标：'), placeholder: 'clean package', required: true },
        { key: 'skipTests', kind: 'check', label: tr('Skip tests', '跳过测试') },
        { key: 'profiles', kind: 'words', label: tr('Profiles:', 'Profile：'), placeholder: tr('As chosen in the Maven window', '同“Maven”窗口里勾选的') },
        { key: 'modules', kind: 'words', label: tr('Modules (-pl):', '模块（-pl）：'), placeholder: 'app, core' },
        { key: 'alsoMake', kind: 'check', label: tr('Also build what they depend on (-am)', '同时构建它们依赖的模块（-am）') },
        sdk('java', 'JDK：'),
        sdk('maven', 'Maven：', 'maven'),
        { key: 'offline', kind: 'check', more: true, label: tr('Work offline (-o)', '离线（-o）') },
        { key: 'updateSnapshots', kind: 'check', more: true, label: tr('Always update snapshots (-U)', '总是更新快照（-U）') },
        { key: 'threads', kind: 'text', more: true, label: tr('Threads (-T):', '线程数（-T）：'), placeholder: '1C' },
        { key: 'settings', kind: 'file', more: true, label: tr('User settings file:', '用户 settings 文件：') },
        { key: 'localRepository', kind: 'dir', more: true, label: tr('Local repository:', '本地仓库：') },
        { ...vmArgs(), more: true, label: 'MAVEN_OPTS：' },
        { ...args(), more: true, label: tr('Other arguments:', '其他参数：') },
      ];
    case 'gradle':
      return [
        { key: 'tasks', kind: 'args', label: tr('Tasks:', '任务：'), placeholder: 'bootRun', required: true },
        sdk('java', 'JDK：'), sdk('gradle', 'Gradle：', 'gradle'),
        { key: 'offline', kind: 'check', more: true, label: tr('Work offline', '离线') },
        { ...args(), label: tr('Other arguments:', '其他参数：') },
      ];
    case 'npm':
      return [
        { key: 'command', kind: 'select', label: tr('Command:', '命令：'), options: ['', 'install', 'ci', 'test', 'start', 'update'].map((v) => ({ value: v, label: v || 'run' })) },
        { key: 'script', kind: 'npmScript', label: tr('Script:', '脚本：') },
        args(),
        sdk('node', 'Node.js：'),
        { key: 'manager', kind: 'select', label: tr('Package manager:', '包管理器：'), options: [{ value: '', label: tr('Detect from the lock file', '按锁文件判断') }, ...['npm', 'yarn', 'pnpm', 'bun'].map((v) => ({ value: v, label: v }))] },
        { key: 'nodeOptions', kind: 'text', more: true, label: tr('Node options:', 'Node 选项：'), placeholder: '--max-old-space-size=4096' },
      ];
    case 'node': return [{ key: 'program', kind: 'file', label: tr('File:', '文件：'), required: true }, args(), sdk('node', 'Node.js：'), { key: 'runtimeArgs', kind: 'args', more: true, label: tr('Node parameters:', 'Node 参数：'), placeholder: '--import tsx' }];
    case 'python':
      return [
        { key: 'program', kind: 'file', label: tr('Script:', '脚本：') },
        { key: 'module', kind: 'text', label: tr('or module (-m):', '或模块（-m）：'), placeholder: 'package.main', comment: tr('Takes precedence over the script', '填写后优先于脚本') },
        args(),
        sdk('python', tr('Interpreter:', '解释器：')),
        { key: 'interpreterArgs', kind: 'args', more: true, label: tr('Interpreter options:', '解释器选项：') },
        { key: 'projectPath', kind: 'check', on: true, more: true, label: tr('Add the project folder to PYTHONPATH', '把项目目录加进 PYTHONPATH') },
      ];
    case 'go': return [{ key: 'command', kind: 'select', label: tr('Command:', '命令：'), options: [{ value: '', label: 'run' }, { value: 'test', label: 'test' }] }, { key: 'package', kind: 'text', label: tr('Package or file:', '包或文件：'), placeholder: './cmd/app' }, args(), sdk('go', 'Go：'), { key: 'buildArgs', kind: 'args', more: true, label: tr('Go tool arguments:', 'go 工具参数：'), placeholder: '-race' }];
    case 'cargo':
      return [
        { key: 'command', kind: 'text', label: tr('Command:', '命令：'), placeholder: 'run' },
        { key: 'package', kind: 'text', label: tr('Package (-p):', '包（-p）：') },
        { key: 'bin', kind: 'text', label: tr('Binary (--bin):', '二进制目标（--bin）：') },
        args(),
        { key: 'release', kind: 'check', label: tr('Release build', '发布模式（--release）') },
        { key: 'features', kind: 'words', more: true, label: 'Features：' },
        { key: 'cargoArgs', kind: 'args', more: true, label: tr('Cargo arguments:', 'cargo 参数：') },
        sdk('rust', tr('Toolchain:', '工具链：'), 'sdk', true),
      ];
    case 'shell':
      return [
        { key: 'command', kind: 'script', label: tr('Command:', '命令：'), required: true },
        { key: 'shell', kind: 'select', label: tr('Run with:', '执行方式：'), options: [{ value: '', label: tr('System default', '系统默认') }, { value: 'cmd', label: 'cmd' }, { value: 'powershell', label: 'PowerShell' }, { value: 'bash', label: 'Bash' }, { value: 'sh', label: 'sh' }] },
      ];
    case 'compound':
      return [
        { key: 'configurations', kind: 'configs', label: tr('Start together:', '一起启动：'), required: true },
        { key: 'stopAll', kind: 'check', label: tr('Stop all of them when one is stopped', '停掉其中一个时全部停止') },
      ];
    default:
      return (declaredRun(t)?.fields ?? []).map((f) => ({
        key: f.key, kind: f.kind, label: extText(f.label), more: f.more, placeholder: f.placeholder, sdk: f.sdk,
        // 第一项是缺省值，不写进配置。
        options: f.kind === 'select' ? f.options?.map((o, i) => ({ value: i ? o : '', label: o })) : undefined,
      }));
  }
}

export function sections(t: RunType): Section[] {
  const main: Section = { fields: own(t) };
  if (t === 'compound') return [main];
  return [
    main,
    {
      title: tr('Environment', '环境'),
      fields: [
        { key: 'cwd', kind: 'dir', label: tr('Working directory:', '工作目录：'), placeholder: tr('Project folder', '项目目录') },
        { key: 'env', kind: 'env', label: tr('Environment variables:', '环境变量：'), placeholder: 'NAME=value' },
        { key: 'envFile', kind: 'args', label: tr('Files with variables:', '变量文件：'), placeholder: '.env .env.local' },
        { key: 'inheritEnv', kind: 'check', on: true, more: true, label: tr('Include system environment variables', '包含系统环境变量') },
        { key: 'encoding', kind: 'text', more: true, label: tr('Output encoding:', '输出编码：'), placeholder: tr('Detected automatically', '自动识别') },
      ],
    },
    {
      title: tr('Launch', '启动'),
      fields: [
        { key: 'port', kind: 'number', label: tr('Port:', '端口：'), comment: tr('Shown as ready once the program accepts connections on it', '程序开始监听这个端口后显示为“就绪”') },
        { key: 'openUrl', kind: 'check', label: tr('Open in browser when ready', '就绪后用浏览器打开') },
        { key: 'url', kind: 'text', more: true, label: tr('Address:', '网址：'), placeholder: 'http://localhost:${port}' },
        { key: 'autoPort', kind: 'check', more: true, label: tr('Use another port when it is taken', '端口被占用时换一个'), comment: tr('The program receives it as PORT and ${port}', '通过环境变量 PORT 和 ${port} 告诉程序') },
        { key: 'before', kind: 'steps', label: tr('Before launch:', '启动前：') },
        { key: 'terminal', kind: 'check', more: true, label: tr('Run in a terminal', '在终端中运行'), comment: tr('For programs that need interactive input', '适合需要交互输入的程序') },
        { key: 'allowParallel', kind: 'check', more: true, label: tr('Allow several instances', '允许同时运行多个') },
        { key: 'stopTimeout', kind: 'number', more: true, label: tr('Seconds to wait when stopping:', '停止时等待的秒数：'), placeholder: t === 'java' || t === 'jar' ? '30' : '10' },
      ],
    },
  ];
}

const empty = (v: unknown) => v === undefined || v === null || v === '' || (Array.isArray(v) && !v.length) || (typeof v === 'object' && !Array.isArray(v) && !Object.keys(v as object).length);

export const isSet = (c: RunConfig, f: FieldDef) => (f.kind === 'check' ? (f.on ? c[f.key] === false : !!c[f.key]) : !empty(c[f.key]));

/** 去掉缺省值与不属于该类型的字段，存下来的文件才简洁。 */
export function clean(c: RunConfig): RunConfig {
  // 不认识的类型是别的版本写下的，一个字也不能丢。
  if (!isKnown(c.type)) return { ...c, name: c.name.trim() };
  const out: RunConfig = { id: c.id, name: c.name.trim(), type: c.type };
  if (c.folder?.trim()) out.folder = c.folder.trim();
  for (const s of sections(c.type)) for (const f of s.fields) if (isSet(c, f)) out[f.key] = typeof c[f.key] === 'string' ? c[f.key].trim() || undefined : c[f.key];
  return out;
}

/** 缺少必填项时说明是哪一项。 */
export function problem(c: RunConfig): string | null {
  if (!c.name.trim()) return tr('Enter a name', '请填写名称');
  for (const f of sections(c.type)[0].fields) if (f.required && !isSet(c, f)) return tr(`${f.label.replace(/[:：]$/, '')} is required`, `请填写${f.label.replace(/[:：]$/, '')}`);
  if (c.type === 'npm' && (!c.command || c.command === 'run') && !c.script) return tr('Script is required', '请填写脚本');
  if (c.type === 'python' && !c.program && !c.module) return tr('Script or module is required', '请填写脚本或模块');
  return null;
}
