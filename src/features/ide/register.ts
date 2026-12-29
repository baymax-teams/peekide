import { registerActions } from '@/actions/registry';
import { without } from '@/host';
import { tr } from '@/i18n';
import { importProjects } from './ImportProjects';
import { initIde } from './store';

if (!without('desktop')) registerActions({ id: 'project.importFromIde', text: () => tr('Import from Another IDE…', '从其他 IDE 导入…'), icon: 'import', run: () => void importProjects() });
initIde();
