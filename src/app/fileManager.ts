/** 系统自带的文件管理器叫什么：[英文, 中文]。 */
import { tr } from '@/i18n';
import { isMac, isWindows } from '@/platform';

export const MANAGER = isMac ? ['Finder', '访达'] : isWindows ? ['Explorer', '资源管理器'] : ['File Manager', '文件管理器'];
export const revealText = () => tr(`${isMac ? 'Reveal' : 'Show'} in ${MANAGER[0]}`, `在${MANAGER[1]}中显示`);
