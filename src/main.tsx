import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './app/App';
import { hostScheme } from './host';
import { platform } from './platform';
import './theme/base.css';

// 设置读取完成前先按系统外观上色，避免首帧闪烁。
const root = document.documentElement;
root.dataset.platform = platform;
root.dataset.theme = hostScheme() ?? (window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark');
root.toggleAttribute('data-host-theme', !!hostScheme());

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
