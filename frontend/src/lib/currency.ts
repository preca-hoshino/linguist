export interface CurrencyOption {
  code: string;
  flag: string;
  label: string;
}

export const DISPLAY_CURRENCIES: readonly CurrencyOption[] = [
  { code: "CNY", flag: "🇨🇳", label: "人民币" },
  { code: "USD", flag: "🇺🇸", label: "美元" },
  { code: "EUR", flag: "🇪🇺", label: "欧元" },
  { code: "GBP", flag: "🇬🇧", label: "英镑" },
  { code: "JPY", flag: "🇯🇵", label: "日元" },
  { code: "HKD", flag: "🇭🇰", label: "港元" },
  { code: "SGD", flag: "🇸🇬", label: "新加坡元" },
  { code: "KRW", flag: "🇰🇷", label: "韩元" },
  { code: "AUD", flag: "🇦🇺", label: "澳元" },
  { code: "CAD", flag: "🇨🇦", label: "加元" },
  { code: "CHF", flag: "🇨🇭", label: "瑞士法郎" },
];

const CURRENCY_FLAGS: Record<string, string> = {
  CNY: "🇨🇳",
  RMB: "🇨🇳",
  USD: "🇺🇸",
  EUR: "🇪🇺",
  GBP: "🇬🇧",
  JPY: "🇯🇵",
  HKD: "🇭🇰",
  TWD: "🇹🇼",
  SGD: "🇸🇬",
  KRW: "🇰🇷",
  AUD: "🇦🇺",
  CAD: "🇨🇦",
  CHF: "🇨🇭",
};

export function currencyFlag(currency: string): string {
  const upper = currency.trim().toUpperCase();
  const known = CURRENCY_FLAGS[upper];
  if (known) return known;
  if (upper.length >= 2) {
    const c0 = upper.charCodeAt(0);
    const c1 = upper.charCodeAt(1);
    if (c0 >= 65 && c0 <= 90 && c1 >= 65 && c1 <= 90) {
      return String.fromCodePoint(0x1f1e6 + c0 - 65, 0x1f1e6 + c1 - 65);
    }
  }
  return "";
}

function trimDecimalZeros(formatted: string): string {
  return formatted.replace(/\.00$/, "").replace(/(\.\d)0$/, "$1");
}

export function formatCompactCurrencyAmount(rawAmount: string | number | null | undefined): string {
  if (rawAmount === null || rawAmount === undefined || rawAmount === "") {
    return "—";
  }
  const num = typeof rawAmount === "number" ? rawAmount : Number(rawAmount);
  if (!Number.isFinite(num)) {
    return "—";
  }
  const abs = Math.abs(num);
  if (abs >= 1_000_000_000) {
    return `${trimDecimalZeros((num / 1_000_000_000).toFixed(2))}B`;
  }
  if (abs >= 1_000_000) {
    return `${trimDecimalZeros((num / 1_000_000).toFixed(2))}M`;
  }
  if (abs >= 1_000) {
    return `${trimDecimalZeros((num / 1_000).toFixed(2))}K`;
  }
  if (abs >= 100 || abs === 0) {
    return Math.round(num).toLocaleString("en-US");
  }
  return trimDecimalZeros(num.toFixed(2));
}
