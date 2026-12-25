import { registerSlot } from '@/app/slots';
import { tr } from '@/i18n';
import { useNotifications } from '@/state/notifications';
import { registerToolWindow } from '@/state/toolWindows';
import { Balloons } from './Balloons';
import { NotificationsView } from './NotificationsView';

registerToolWindow({
  id: 'notifications', title: () => tr('Notifications', '通知'), icon: 'twNotifications_20', menuIcon: 'twNotifications', edge: 'right', order: 100,
  useDot: () => useNotifications((s) => s.items.some((n) => !n.read)),
  component: NotificationsView,
});
registerSlot('overlay', Balloons);
