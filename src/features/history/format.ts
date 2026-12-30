/** 哈希与文件名的显示。 */
import type { Hash } from '@/api/contract';

export const shortHash = (h: Hash) => h.slice(0, 8);
export const fileName = (path: string) => path.slice(path.lastIndexOf('/') + 1);
export const parentDir = (path: string) => (path.includes('/') ? path.slice(0, path.lastIndexOf('/')) : '');
