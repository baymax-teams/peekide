import large from '../../design/icon.svg?raw';
import small from '../../design/icon-small.svg?raw';

const tight = large.replace('viewBox="0 0 1024 1024"', 'viewBox="100 100 824 824"');
const url = (svg: string) => `data:image/svg+xml,${encodeURIComponent(svg)}`;

/** 应用标志，直接用 design/ 下的两份图标；小尺寸用简化的那份。 */
export function Logo({ size = 28 }: { size?: number }) {
  return <img src={url(size <= 32 ? small : tight)} width={size} height={size} alt="" aria-hidden draggable={false} style={{ flex: 'none' }} />;
}
