import { addFilePreview } from '@/app/fileHooks';
import { MarkdownPreview } from './Preview';

addFilePreview({ id: 'markdown', test: /\.(md|markdown|mdx)$/i, component: MarkdownPreview });
