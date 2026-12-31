import { LanguagesPage } from './LanguagesPage';
import { LangPage } from '@/features/lang/LangPage';
import { McpPage } from '@/features/mcp/McpPage';
import { SdkPage } from '@/features/sdk/SdkPage';
import { ShelfLocationField } from '@/features/shelf/LocationField';
import { without } from '@/host';
import { followText, tr } from '@/i18n';
import { ConfirmationsField, ColumnsField, GitExecutableField, MappingsPage, ProtectedBranchesField, UpdatePathsField, DefaultAppsField, OpenInToolsField, CommandLineField } from './customFields';
import { menuModeNames } from '@/app/menu';
import { KeymapPage } from './KeymapPage';
import type { Page } from './schema';
import { hasSystemMenu, isMac, isWindows } from '@/platform';

const DESKTOP_PATHS = ['appearance.externalEditor', 'appearance.openFilesIn', 'appearance.openWith', 'appearance.folderMenu', 'appearance.commandLine', 'ui.update.autoCheck', 'git.executable'];
const DESKTOP_FIELDS: unknown[] = [DefaultAppsField, OpenInToolsField, CommandLineField];
/** 左侧的次序：常用的在前。没列出的排在最后。 */
const ORDER = ['appearance', 'system', 'keymap', 'confirmation', 'editor', 'lang', 'diff', 'languages', 'sdk', 'git', 'commit', 'changelists', 'shelf', 'log', 'mappings', 'opening', 'mcp'];
const place = (p: Page) => (ORDER.indexOf(p.id) + 1 || ORDER.length + 1);

/** 每次调用重新生成，文案随当前语言。 */
export function settingsPages(): Page[] {
  const vcs = tr('Version Control', '版本控制');
  const behavior = tr('Appearance & Behavior', '外观与行为');
  const editor = tr('Editor', '编辑器');
  const tools = tr('Tools', '工具');
  const stagingOff = (s: { git: { stagingAreaEnabled: boolean } }) => !s.git.stagingAreaEnabled;
  const pages: Page[] = [
    {
      id: 'appearance', title: tr('Appearance', '外观'), parent: behavior,
      groups: [
        {
          fields: [
            { kind: 'select', path: 'appearance.theme', label: tr('Theme:', '主题：'), options: [{ value: 'system', label: followText() }, { value: 'dark', label: tr('Dark', '深色') }, { value: 'light', label: tr('Light', '浅色') }] },
            { kind: 'select', path: 'appearance.language', label: tr('Language:', '语言：'), options: [{ value: 'system', label: followText() }, { value: 'zh', label: '简体中文' }, { value: 'en', label: 'English' }] },
            { kind: 'number', path: 'appearance.uiFontSize', label: tr('Interface font size:', '界面字号：'), min: 9, max: 24 },
            // macOS 的菜单在系统菜单栏里，没有这一项。
            ...(hasSystemMenu ? [] : [{ kind: 'select' as const, path: 'ui.shell.mainMenu' as const, label: tr('Main menu:', '主菜单：'), options: menuModeNames().map(([value, label]) => ({ value, label })) }]),
            { kind: 'check', path: 'appearance.compactMode', label: tr('Compact mode', '紧凑模式'), comment: tr('UI elements take up less screen space', '界面元素占用更少的屏幕空间') },
            { kind: 'check', path: 'ui.shell.projectColors', label: tr('Use project colors in main toolbar', '在主工具栏使用项目颜色'), comment: tr('Distinguish projects with the toolbar gradient at a glance', '用工具栏的渐变色一眼区分项目') },
          ],
        },
      ],
    },
    {
      id: 'system', title: tr('System', '系统'), parent: behavior,
      groups: [
        {
          title: tr('Projects', '项目'),
          fields: [
            { kind: 'check', path: 'appearance.reopenLastProject', label: tr('Reopen projects on startup', '启动时重新打开项目') },
            { kind: 'check', path: 'appearance.restoreTabs', label: tr('Reopen the files that were open in a project', '打开项目时恢复上次开着的文件') },
            {
              kind: 'select', path: 'ui.doNotAsk.openProject', label: tr('When another project is opened:', '打开另一个项目时：'),
              options: [
                { value: '', label: tr('Ask every time', '每次询问') },
                ...(without('desktop') ? [] : [{ value: 'extra', label: tr('New window', '新窗口') }]),
                { value: 'ok', label: tr('This window', '当前窗口') },
                { value: 'tabs', label: tr('This window, with project tabs', '当前窗口，并显示项目标签') },
              ],
              comment: tr('Files, terminals and running programs are still there when you switch back in the same window', '在当前窗口里换项目，再换回来时，打开的文件、终端和运行中的程序都还在'),
            },
            ...(without('desktop') ? [] : [{
              kind: 'select' as const, path: 'ui.shell.closeWindow' as const, label: tr('When a window is closed:', '关闭窗口时：'),
              options: [
                { value: '', label: tr('Ask if programs are running', '有程序在运行时询问') },
                { value: 'stop', label: tr('Stop the programs and close', '停止程序，直接关闭') },
                { value: 'always', label: tr('Always ask', '每次都询问') },
              ],
              comment: tr('You are always asked about unsaved content and Git operations in progress', '还没存好的内容、正在进行的 Git 操作，不论选哪一项都会询问'),
            }]),
          ],
        },
        { title: tr('Updates', '更新'), fields: [{ kind: 'check', path: 'ui.update.autoCheck', label: tr('Check for updates automatically', '自动检查更新'), comment: tr('Asks GitHub for the latest version on startup and every 6 hours. Nothing is downloaded until you confirm', '启动时和每隔 6 小时向 GitHub 查询最新版本，确认之后才会下载') }] },
      ],
    },
    { id: 'keymap', title: tr('Keymap', '键盘快捷键'), parent: behavior, component: KeymapPage, paths: [isMac ? 'ui.keymap.mac' : 'ui.keymap.win'], keywords: [tr('Keyboard shortcuts', '快捷键 键位')] },
    {
      id: 'confirmation', title: tr('Confirmation', '确认'), parent: behavior,
      groups: [
        { title: tr("Don't ask again", '不再询问'), fields: [{ kind: 'custom', label: tr('Remembered answers', '已记住的选择'), component: ConfirmationsField }] },
      ],
    },
    {
      id: 'editor', title: tr('Font and Scrolling', '字体与滚动'), parent: editor,
      groups: [
        {
          fields: [
            { kind: 'text', path: 'appearance.editorFont', label: tr('Font:', '字体：'), placeholder: 'Geist Mono', comment: tr('Leave empty to use the built-in font', '留空则用内置字体') },
            { kind: 'number', path: 'appearance.editorFontSize', label: tr('Size:', '字号：'), min: 8, max: 40 },
            { kind: 'check', path: 'ui.editor.smoothScrolling', label: tr('Smooth scrolling', '平滑滚动') },
          ],
        },
      ],
    },
    { id: 'lang', title: tr('Code Intelligence', '代码理解'), parent: editor, component: LangPage, paths: [], keywords: ['LSP language server Go to definition completion Java TypeScript Python Go Rust gopls rust-analyzer jdtls ty', tr('language server completion', '语言服务器 跳转 补全')] },
    { id: 'languages', title: tr('Languages', '语言'), parent: tr('Build and Run', '构建与运行'), component: LanguagesPage, paths: [], keywords: ['Java Maven Gradle JavaScript TypeScript Node.js Python Go Rust', tr('turn off hide', '关闭 隐藏')] },
    { id: 'sdk', title: 'SDK', parent: tr('Build and Run', '构建与运行'), component: SdkPage, paths: [], keywords: ['JDK Java Maven Gradle Node.js Python Go Rust virtualenv'] },
    {
      id: 'opening', title: tr('Opening Files', '打开方式'), parent: tools, keywords: ['ChatGPT Codex PATH peekide', tr('Open with external editor command line', '右键菜单 命令行 外部编辑器 默认程序')],
      groups: [
        {
          title: tr('From Other Programs', '从其他程序打开'),
          fields: [
            {
              kind: 'select', path: 'appearance.openFilesIn', label: tr('When a single file is opened:', '打开单个文件时：'),
              options: [{ value: 'file', label: tr('Show only the file', '只看这个文件') }, { value: 'project', label: tr('Open its project', '打开所在项目') }, { value: 'ask', label: tr('Ask every time', '每次询问') }],
              comment: tr('From the file manager or another tool. A file that belongs to a project already open is always shown there', '指从文件管理器或其他工具打开。文件属于已经打开的项目时，总是在那个窗口里显示'),
            },
            ...(isWindows ? [
              { kind: 'check' as const, path: 'appearance.openWith' as const, label: tr('Offer PeekIDE under “Open with” for code files', '在代码文件的“打开方式”里列出 PeekIDE'), comment: tr('Also accepts peekide:// links from other tools. Your default programs are not changed', '同时接受其他工具发来的 peekide:// 链接。不会改动现在的默认程序') },
              { kind: 'check' as const, path: 'appearance.folderMenu' as const, label: tr('Add “Open in PeekIDE” to the context menu of folders', '在文件夹的右键菜单里加上“在 PeekIDE 中打开”') },
              { kind: 'custom' as const, label: tr('Default programs:', '默认程序：'), component: DefaultAppsField },
            ] : []),
          ],
        },
        {
          title: tr('Tools with Their Own List', '有自己名单的工具'),
          fields: [{ kind: 'custom', label: '', component: OpenInToolsField, keywords: ['ChatGPT Codex'] }],
        },
        {
          title: tr('Command Line', '命令行'),
          fields: [
            ...(isWindows ? [{ kind: 'check' as const, path: 'appearance.commandLine' as const, label: tr('Make the peekide command available in terminals', '在终端里可以直接用 peekide 命令'), comment: tr('Adds the installation folder to your PATH. AI tools use it to find PeekIDE. Takes effect in terminals opened afterwards', '把安装目录加进你的 PATH，AI 工具也靠它找到 PeekIDE。之后新开的终端里生效') }] : []),
            ...(isMac ? [{ kind: 'custom' as const, label: tr('Command line:', '命令行：'), component: CommandLineField }] : []),
          ],
        },
        {
          title: tr('Opening Files Elsewhere', '用别的程序打开'),
          fields: [
            {
              kind: 'text', path: 'appearance.externalEditor', label: tr('External editor:', '外部编辑器：'), mono: true, placeholder: 'code -g {file}:{line}',
              comment: tr('Command used by “Open in External Editor”. {file} and {line} are replaced. Leave empty to use the system default application.', '“在外部编辑器中打开”使用的命令，{file} 与 {line} 会被替换。留空则用系统默认程序打开。'),
            },
          ],
        },
      ],
    },
    { id: 'mcp', title: tr('AI Access', 'AI 接入'), parent: tools, component: McpPage, paths: [], keywords: ['MCP Claude Code Cursor Codex AI agent'] },
    {
      id: 'mappings', title: tr('Directory Mappings', '目录映射'), parent: vcs, component: MappingsPage,
      keywords: [tr('Unregistered roots Enable automatic mapping detection', '未登记的根 启用自动检测映射')],
    },
    {
      id: 'changelists', title: tr('Changelists', '变更列表'), parent: vcs,
      groups: [
        {
          fields: [
            { kind: 'check', path: 'changes.changelistsEnabled', label: tr('Enable changelists', '启用变更列表'), enabled: stagingOff, comment: tr('Not available while the staging area is enabled', '启用暂存区时不可用') },
            { kind: 'check', path: 'changes.partialChangelistsEnabled', label: tr('Allow putting changes within one file into different changelists', '允许把同一文件中的更改放入不同的变更列表'), enabled: (s) => stagingOff(s) && s.changes.changelistsEnabled },
            { kind: 'check', path: 'changes.createChangelistsAutomatically', label: tr('Create changelists automatically', '自动创建变更列表'), enabled: (s) => stagingOff(s) && s.changes.changelistsEnabled, comment: tr('Conflicting cherry-picks and reverts get a temporary changelist', '拣选或还原遇到冲突时，使用临时变更列表') },
            {
              kind: 'radio', path: 'changes.deleteEmptyInactiveList', label: tr('When an empty changelist becomes inactive:', '空的变更列表变为非活动时：'), enabled: (s) => stagingOff(s) && s.changes.changelistsEnabled,
              options: [{ value: 'ask', label: tr('Show options', '显示选项') }, { value: 'yes', label: tr('Remove silently', '直接移除') }, { value: 'no', label: tr('Do nothing', '不处理') }],
            },
          ],
        },
        {
          title: tr('Changes view', '更改视图'),
          fields: [
            { kind: 'check', path: 'changes.groupByDirectory', label: tr('Group by directory', '按目录分组') },
            { kind: 'check', path: 'changes.groupByRepository', label: tr('Group by repository', '按仓库分组') },
            { kind: 'check', path: 'changes.showIgnored', label: tr('Show ignored files', '显示已忽略的文件') },
          ],
        },
      ],
    },
    {
      id: 'commit', title: tr('Commit', '提交'), parent: vcs,
      groups: [
        {
          fields: [
            { kind: 'check', path: 'commit.clearInitialMessage', label: tr('Clear initial commit message', '清空初始提交消息') },
            { kind: 'check', path: 'ui.commit.showMargin', label: tr('Show right margin', '显示右边距线') },
            { kind: 'check', path: 'ui.commit.wrapOnTyping', label: tr('Wrap when typing reaches right margin', '输入到达右边距时换行') },
            { kind: 'number', path: 'commit.recentMessagesLimit', label: tr('Commit message history size:', '提交消息历史条数：'), min: 1, max: 500 },
          ],
        },
        {
          title: tr('Commit message inspections', '提交消息检查'),
          fields: [
            { kind: 'check', path: 'commit.checkBlankLine', label: tr('Blank line between subject and body', '主题与正文之间空一行') },
            { kind: 'checkNumber', path: 'commit.checkSubjectLimit', number: 'commit.subjectLimit', label: tr('Limit subject line to {0} characters', '主题行不超过 {0} 个字符'), min: 1, max: 500 },
            { kind: 'checkNumber', path: 'commit.checkBodyLimit', number: 'commit.bodyLimit', label: tr('Limit body line to {0} characters', '正文行不超过 {0} 个字符'), min: 1, max: 500 },
          ],
        },
        {
          title: tr('Commit Checks', '提交检查'),
          fields: [
            { kind: 'check', path: 'commit.checkTodo', label: tr('Check TODO', '检查 TODO') },
            { kind: 'check', path: 'commit.checkConflictMarkers', label: tr('Check for conflict markers', '检查冲突标记') },
            { kind: 'check', path: 'git.runHooks', label: tr('Run Git hooks', '运行 Git 钩子') },
          ],
        },
        {
          title: tr('Signature', '签名'),
          fields: [
            { kind: 'check', path: 'commit.signOff', label: tr('Sign-off commit', '提交时附加 Signed-off-by') },
            { kind: 'check', path: 'commit.gpgSign', label: tr('Sign commits with GPG key', '使用 GPG 密钥签名提交') },
            { kind: 'text', path: 'commit.gpgKey', label: tr('GPG key:', 'GPG 密钥：'), indent: true, mono: true, enabled: (s) => s.commit.gpgSign, placeholder: tr('Default key from Git config', '使用 Git 配置中的默认密钥') },
          ],
        },
      ],
    },
    {
      id: 'shelf', title: tr('Shelf', '搁置'), parent: vcs,
      groups: [
        {
          fields: [
            { kind: 'check', path: 'git.combinedStashesAndShelves', label: tr('Combine stashes and shelves in one tab', '在同一标签中显示贮藏与搁置') },
            {
              kind: 'radio', path: 'git.saveChangesPolicy', label: tr('Clean working tree using:', '清理工作树的方式：'), options: [{ value: 'shelve', label: tr('Shelve', '搁置') }, { value: 'stash', label: tr('Stash', '贮藏') }],
              comment: tr('Used to save local changes before update, rebase and checkout', '更新、变基、签出之前用于保存本地更改'),
            },
            { kind: 'check', path: 'ui.shelf.removeApplied', label: tr('Remove successfully applied files from the shelf', '从搁置中移除成功应用的文件') },
            { kind: 'custom', label: tr('Shelves location:', '搁置位置：'), component: ShelfLocationField },
          ],
        },
      ],
    },
    {
      id: 'git', title: 'Git', parent: vcs,
      groups: [
        { fields: [{ kind: 'custom', label: tr('Path to Git executable:', 'Git 可执行文件路径：'), component: GitExecutableField, paths: ['git.executable'] }] },
        {
          title: tr('Commit', '提交'),
          fields: [
            { kind: 'check', path: 'git.stagingAreaEnabled', label: tr('Enable staging area', '启用暂存区'), comment: tr('This will disable changelists support', '启用后将停用变更列表') },
            { kind: 'check', path: 'git.warnAboutCrlf', label: tr('Warn if CRLF line separators are about to be committed', '提交 CRLF 换行符前发出警告') },
            { kind: 'check', path: 'git.warnAboutDetachedHead', label: tr('Warn when committing in detached HEAD or during rebase', '在游离的 HEAD 或变基过程中提交时发出警告') },
            { kind: 'checkNumber', path: 'git.warnAboutLargeFiles', number: 'git.largeFileLimitMb', label: tr('Warn when committing files larger than {0} MB', '提交大于 {0} MB 的文件时发出警告'), min: 1, max: 100000 },
            { kind: 'check', path: 'git.warnAboutBadFileNames', label: tr('Warn when committing files with names that might cause issues on other systems', '提交在其他系统上可能有问题的文件名时发出警告') },
            { kind: 'check', path: 'git.cherryPickAddSuffix', label: tr("Add the 'cherry-picked from <hash>' suffix when picking commits pushed to protected branches", '拣选已推送到受保护分支的提交时添加 “cherry-picked from <hash>” 后缀') },
          ],
        },
        {
          title: tr('Push', '推送'),
          fields: [
            { kind: 'check', path: 'git.autoUpdateIfPushRejected', label: tr('Auto-update if push of the current branch was rejected', '当前分支推送被拒绝时自动更新') },
            { kind: 'check', path: 'git.previewPushOnCommitAndPush', label: tr('Show Push dialog for Commit and Push', '“提交并推送”时显示推送对话框') },
            { kind: 'check', path: 'git.previewPushProtectedOnly', indent: true, label: tr('Show Push dialog only when committing to protected branches', '仅在提交到受保护分支时显示'), enabled: (s) => s.git.previewPushOnCommitAndPush },
            { kind: 'custom', label: tr('Protected branches:', '受保护的分支：'), component: ProtectedBranchesField, paths: ['git.protectedBranches'] },
            { kind: 'select', path: 'git.pushTags', label: tr('Push tags:', '推送标记：'), options: [{ value: 'none', label: tr('None', '不推送') }, { value: 'all', label: tr('All', '全部') }, { value: 'followTags', label: tr('Current Branch', '当前分支') }] },
          ],
        },
        {
          title: tr('Update', '更新'),
          fields: [
            { kind: 'radio', path: 'git.updateMethod', label: tr('Update method:', '更新方式：'), options: [{ value: 'merge', label: tr('Merge', '合并') }, { value: 'rebase', label: tr('Rebase', '变基') }] },
            { kind: 'radio', path: 'git.saveChangesPolicy', label: tr('Clean working tree using:', '清理工作树的方式：'), options: [{ value: 'stash', label: tr('Stash', '贮藏') }, { value: 'shelve', label: tr('Shelve', '搁置') }] },
            { kind: 'custom', label: tr('Filter "Update Project" information by paths:', '按路径过滤“更新项目”信息：'), component: UpdatePathsField, paths: ['ui.sync.updatePaths'] },
            { kind: 'checkNumber', path: 'git.autoFetch', number: 'git.autoFetchIntervalMinutes', label: tr('Fetch remote changes automatically every {0} minutes', '每 {0} 分钟自动获取远程更改'), min: 1, max: 1440 },
            {
              kind: 'check', path: 'ui.sync.checkIncoming', label: tr('Check remote for incoming changes', '检查远程是否有传入的更改'), enabled: (s) => !s.git.autoFetch,
              comment: tr('Runs git ls-remote every 20 minutes. Not needed while changes are fetched automatically', '每 20 分钟执行一次 git ls-remote；自动获取开启时不需要'),
            },
            { kind: 'check', path: 'git.fetchPrune', label: tr('Remove deleted remote branches on fetch', '获取时移除远程已删除的分支') },
            { kind: 'select', path: 'git.fetchTagsMode', label: tr('Fetch tags:', '获取标记：'), options: [{ value: '', label: tr('Auto', '自动') }, { value: '--prune-tags', label: tr('Sync', '同步') }, { value: '--tags', label: tr('Always', '始终') }, { value: '--no-tags', label: tr('Never', '从不') }] },
            { kind: 'check', path: 'git.syncBranches', label: tr('Execute branch operations on all roots', '对所有根执行分支操作') },
            { kind: 'check', path: 'git.useCredentialHelper', label: tr('Use credential helper', '使用凭据助手') },
          ],
        },
      ],
    },
    {
      id: 'log', title: tr('Log', '日志'), parent: vcs,
      groups: [
        {
          title: tr('References', '引用'),
          fields: [
            { kind: 'check', path: 'log.compactReferences', label: tr('Show only the first reference for a commit in the table', '表格中每个提交只显示第一个引用') },
            { kind: 'check', path: 'log.showRefNames', label: tr('Show tag names in the table', '在表格中显示标记名称') },
            { kind: 'check', path: 'log.labelsOnLeft', label: tr('Show references on the left of commit message', '引用显示在提交消息左侧') },
          ],
        },
        {
          title: tr('Table', '表格'),
          fields: [
            { kind: 'custom', label: tr('Visible columns:', '可见的列：'), component: ColumnsField, paths: ['log.columns'], keywords: [tr('Author Hash Date', '作者 哈希 日期')] },
            { kind: 'check', path: 'log.showCommitTimestamp', label: tr('Show the time when the change was committed rather than authored', '显示提交时间而不是创作时间') },
            { kind: 'check', path: 'log.showLongEdges', label: tr('Show long edges', '显示长连线') },
            { kind: 'select', path: 'log.sort', label: tr('IntelliSort:', '智能排序：'), options: [{ value: 'off', label: tr('Off', '关闭') }, { value: 'bek', label: tr('Standard', '标准') }, { value: 'linear', label: tr('Linear', '线性') }] },
            { kind: 'select', path: 'log.branchClickAction', label: tr('Single click on a branch:', '单击分支时：'), options: [{ value: 'navigate', label: tr('Navigate log to branch head', '定位到分支头') }, { value: 'filter', label: tr('Update branch filter', '更新分支过滤') }, { value: 'none', label: tr('Do nothing', '不处理') }] },
          ],
        },
        {
          title: tr('Highlight', '高亮'),
          fields: [
            { kind: 'check', path: 'log.highlightMyCommits', label: tr('My commits', '我的提交') },
            { kind: 'check', path: 'log.highlightMergeCommits', label: tr('Merge commits', '合并提交') },
            { kind: 'check', path: 'log.highlightCurrentBranch', label: tr('Current branch', '当前分支') },
          ],
        },
        {
          title: tr('Panels', '面板'),
          fields: [
            { kind: 'check', path: 'log.showBranchesPanel', label: tr('Show Git branches', '显示 Git 分支') },
            { kind: 'check', path: 'log.showDetails', label: tr('Show commit details', '显示提交详情') },
            { kind: 'check', path: 'log.showDiffPreview', label: tr('Show the diff preview panel', '显示差异预览面板') },
            { kind: 'check', path: 'ui.log.diffPreviewRight', indent: true, label: tr('Place it on the right', '显示在右侧'), enabled: (s) => s.log.showDiffPreview },
            { kind: 'check', path: 'log.showChangesFromParents', label: tr('Display changes to each merged commit separately', '分别显示相对每个父提交的更改') },
          ],
        },
        {
          title: tr('File History', '文件历史'),
          fields: [
            { kind: 'check', path: 'ui.vcs.history.showDetails', label: tr('Display details panel', '显示详情面板') },
            { kind: 'check', path: 'ui.vcs.history.showDiffPreview', label: tr('Show the diff preview panel', '显示差异预览面板') },
            { kind: 'check', path: 'ui.vcs.history.diffPreviewAtBottom', indent: true, label: tr('Place it at the bottom', '显示在底部'), enabled: (s) => (s.ui['vcs.history.showDiffPreview'] ?? true) !== false },
          ],
        },
      ],
    },
    {
      id: 'diff', title: tr('Diff & Merge', '差异与合并'), parent: editor,
      groups: [
        {
          title: tr('Diff', '差异'),
          fields: [
            { kind: 'select', path: 'diff.viewer', label: tr('Default viewer:', '默认查看器：'), options: [{ value: 'side', label: tr('Side-by-side viewer', '并排查看器') }, { value: 'unified', label: tr('Unified viewer', '统一查看器') }] },
            {
              kind: 'select', path: 'diff.ignorePolicy', label: tr('Whitespace:', '空白：'),
              options: [{ value: 'default', label: tr('Do not ignore', '不忽略') }, { value: 'trim', label: tr('Trim whitespaces', '忽略行首尾空白') }, { value: 'ignoreWhitespace', label: tr('Ignore whitespaces', '忽略空白') }, { value: 'ignoreWhitespaceEmptyLines', label: tr('Ignore whitespaces and empty lines', '忽略空白和空行') }],
            },
            {
              kind: 'select', path: 'diff.highlightPolicy', label: tr('Highlighting:', '高亮方式：'),
              options: [{ value: 'words', label: tr('Highlight words', '按词高亮') }, { value: 'lines', label: tr('Highlight lines', '按行高亮') }, { value: 'split', label: tr('Highlight split changes', '高亮拆分的更改') }, { value: 'chars', label: tr('Highlight characters', '按字符高亮') }, { value: 'none', label: tr('Do not highlight', '不高亮') }],
            },
            { kind: 'check', path: 'diff.syncScroll', label: tr('Synchronize scrolling', '同步滚动') },
            { kind: 'check', path: 'diff.alignChanges', label: tr('Align changes in side-by-side viewer', '在并排查看器中对齐更改') },
            { kind: 'check', path: 'diff.collapseUnchanged', label: tr('Collapse unchanged fragments', '折叠未更改的片段') },
            { kind: 'number', path: 'diff.contextLines', label: tr('Context lines:', '上下文行数：'), min: 0, max: 100, enabled: (s) => s.diff.collapseUnchanged },
            { kind: 'check', path: 'diff.goToNextFile', label: tr('Go to the next file after reaching last change', '到达最后一处更改后转到下一个文件') },
          ],
        },
        {
          title: tr('Editor', '编辑器'),
          fields: [
            { kind: 'check', path: 'diff.showLineNumbers', label: tr('Show line numbers', '显示行号') },
            { kind: 'check', path: 'diff.showWhitespaces', label: tr('Show whitespaces', '显示空白字符') },
            { kind: 'check', path: 'diff.softWraps', label: tr('Use soft wraps', '自动换行') },
          ],
        },
        { title: tr('Merge', '合并'), fields: [{ kind: 'check', path: 'diff.autoApplyNonConflicted', label: tr('Automatically apply non-conflicting changes', '自动应用无冲突的更改') }] },
      ],
    },
  ];
  // 只对桌面程序有意义的设置项。
  const kept = (f: { path?: string; paths?: string[]; component?: unknown }) => !without('desktop') || !(DESKTOP_PATHS.some((x) => x === f.path || f.paths?.includes(x)) || DESKTOP_FIELDS.includes(f.component));
  const shown = pages.filter((p) => !without(p.id)).map((p) => (p.groups ? { ...p, groups: p.groups.map((g) => ({ ...g, fields: g.fields.filter(kept) })).filter((g) => g.fields.length) } : p)).filter((p) => !p.groups || p.groups.length);
  return shown.sort((a, b) => place(a) - place(b)).map((p) => ({ ...p, path: [tr('Settings', '设置'), p.parent, p.title].filter(Boolean).join(' › ') }));
}
