import { useTranslation } from "react-i18next";

export function SkipToMain() {
  const { t } = useTranslation();
  return (
    <a
      href="#content"
      className="fixed start-4 top-0 z-100 -translate-y-full rounded-md bg-primary px-4 py-2 text-sm font-medium text-primary-foreground shadow-md transition-transform focus:translate-y-4"
    >
      {t("common.skipToMain")}
    </a>
  );
}
