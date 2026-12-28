import { useLocation } from "react-router";

export interface DetailLinkState {
  /** List query string captured when navigating from a list page. */
  listSearch?: string;
}

/**
 * Resolves the back-to-list URL, restoring the list's query string when the
 * detail page was opened from a filtered list.
 */
export function useDetailBackTo(defaultTo: string): string {
  const location = useLocation();
  const state = location.state as DetailLinkState | null;
  const search = state?.listSearch;
  if (!search) return defaultTo;
  return `${defaultTo}${search.startsWith("?") ? search : `?${search}`}`;
}

/** Builds the Link state payload so detail pages can return to the filtered list. */
export function listStateFor(search: string): DetailLinkState {
  return { listSearch: search };
}
