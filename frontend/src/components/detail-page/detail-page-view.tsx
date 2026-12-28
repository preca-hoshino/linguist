import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { DetailBannerSkeleton, DetailErrorState, DetailNotFound } from "./detail-states";
import type { DetailDataState } from "./use-detail-data";

export interface DetailPageViewProps<T> {
  backTo: string;
  state: DetailDataState<T>;
  /** Pre-formatted error text; falls back to a generic load failure label. */
  errorMessage?: string | null;
  renderBanner: (data: T) => ReactNode;
}

/**
 * Renders the standard detail-page states: loading skeleton, not-found,
 * error with retry, or the data-driven banner.
 */
export function DetailPageView<T>({
  backTo,
  state,
  errorMessage,
  renderBanner,
}: DetailPageViewProps<T>) {
  const { t } = useTranslation();

  if (state.isInitialLoading) {
    return <DetailBannerSkeleton backTo={backTo} />;
  }

  if (state.notFound) {
    return <DetailNotFound backTo={backTo} />;
  }

  if (state.data === undefined) {
    return (
      <DetailErrorState
        backTo={backTo}
        message={errorMessage ?? t("detail.loadFailed")}
        onRetry={state.refresh}
      />
    );
  }

  return <div className="space-y-6">{renderBanner(state.data)}</div>;
}
