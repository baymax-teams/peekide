/** 应用标志：字母 P 的圆圈是一只往旁边看的眼睛。小尺寸线条更粗，与 design/ 下的两份图标一致。 */
export function Logo({ size = 28 }: { size?: number }) {
  if (size <= 32)
    return (
      <svg width={size} height={size} viewBox="0 0 16 16" aria-hidden style={{ flex: 'none' }}>
        <rect width="16" height="16" rx="3.6" fill="#FFB21A" />
        <path d="M4.9 12.9V7" fill="none" stroke="#1B1A17" strokeWidth="2.1" strokeLinecap="round" />
        <circle cx="8.5" cy="6.6" r="3.6" fill="#FFFFFF" stroke="#1B1A17" strokeWidth="2.1" />
        <circle cx="9.2" cy="6.6" r="1.35" fill="#1B1A17" />
      </svg>
    );
  return (
    <svg width={size} height={size} viewBox="100 100 824 824" aria-hidden style={{ flex: 'none' }}>
      <rect x="100" y="100" width="824" height="824" rx="190" fill="#FFB21A" />
      <path d="M346 764V492" fill="none" stroke="#1B1A17" strokeWidth="104" strokeLinecap="round" />
      <circle cx="528" cy="474" r="182" fill="#FFFFFF" stroke="#1B1A17" strokeWidth="104" />
      <circle cx="566" cy="474" r="72" fill="#1B1A17" />
    </svg>
  );
}
