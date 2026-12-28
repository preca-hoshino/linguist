import { useEffect } from "react";
import { useTranslation } from "react-i18next";

/** Keeps `document.title` in sync with the current detail entity. */
export function usePageTitle(title: string | null | undefined) {
  const { t } = useTranslation();

  useEffect(() => {
    const brand = t("brand.pageTitle");
    document.title = title ? `${title} · ${brand}` : brand;
    return () => {
      document.title = brand;
    };
  }, [title, t]);
}
