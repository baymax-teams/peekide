import { registerActions } from '@/actions/registry';
import { tr } from '@/i18n';
import { canUpdate, checkNow, initUpdates } from './store';

registerActions({ id: 'app.checkUpdates', text: () => tr('Check for Updates…', '检查更新…'), isVisible: canUpdate, run: () => void checkNow() });
initUpdates();
