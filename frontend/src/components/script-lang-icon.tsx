export function ScriptLangIcon({ ext, size = 16 }: { ext: ".ts" | ".js"; size?: number }) {
  const isJs = ext === ".js";
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" aria-hidden="true" className="shrink-0">
      <rect width="24" height="24" rx="5" fill={isJs ? "#F7DF1E" : "#3178C6"} />
      <text
        x="12"
        y="12.5"
        dominantBaseline="central"
        textAnchor="middle"
        fill={isJs ? "#1A1A1A" : "#FFFFFF"}
        fontFamily="Arial, sans-serif"
        fontSize="11"
        fontWeight="700"
        letterSpacing="-0.5"
      >
        {isJs ? "JS" : "TS"}
      </text>
    </svg>
  );
}
