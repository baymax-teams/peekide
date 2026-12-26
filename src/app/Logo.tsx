/** 应用标志：一笔画出的 S，末端是运行键。小尺寸线条更粗，与 design/ 下的两份图标一致。 */
export function Logo({ size = 28 }: { size?: number }) {
  if (size <= 32)
    return (
      <svg width={size} height={size} viewBox="0 0 16 16" aria-hidden style={{ flex: 'none' }}>
        <rect width="16" height="16" rx="3.6" fill="#FFB21A" />
        <path d="M3.4 12.4H9.7a2.1 2.1 0 0 0 0-4.2H6.3a2.1 2.1 0 0 1 0-4.2H7.2" fill="none" stroke="#1B1A17" strokeWidth="2.1" strokeLinecap="round" />
        <path d="M9.9 2.3L13.1 4L9.9 5.7Z" fill="#FFFFFF" stroke="#FFFFFF" strokeLinejoin="round" />
      </svg>
    );
  return (
    <svg width={size} height={size} viewBox="100 100 824 824" aria-hidden style={{ flex: 'none' }}>
      <rect x="100" y="100" width="824" height="824" rx="190" fill="#FFB21A" />
      <g transform="translate(-6 18)">
        <path d="M300 716H596a102 102 0 0 0 0-204H412a102 102 0 0 1 0-204H512" fill="none" stroke="#1B1A17" strokeWidth="96" strokeLinecap="round" />
        <path d="M618 208L768 308L618 408Z" fill="#FFFFFF" stroke="#FFFFFF" strokeWidth="46" strokeLinejoin="round" />
      </g>
    </svg>
  );
}
