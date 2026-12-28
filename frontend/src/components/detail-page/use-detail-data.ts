import { useCallback, useEffect, useState } from "react";

type RequestState<T> = { data: T; error?: never } | { data?: never; error: unknown };

/** Reads a numeric `status` from API error objects (catalog, MCP, billing). */
export function errorStatus(error: unknown): number | null {
  if (typeof error !== "object" || error === null || !("status" in error)) return null;
  const status = (error as { status?: unknown }).status;
  return typeof status === "number" ? status : null;
}

export function isNotFoundError(error: unknown): boolean {
  return errorStatus(error) === 404;
}

export interface DetailDataState<T> {
  data: T | undefined;
  error: unknown;
  notFound: boolean;
  isInitialLoading: boolean;
  isFetching: boolean;
  refresh: () => void;
}

/**
 * Shared detail-page data hook: keeps the previous payload while refetching,
 * exposes a manual refresh trigger, and flags 404 responses.
 */
export function useDetailData<T>(request: (signal: AbortSignal) => Promise<T>): DetailDataState<T> {
  const [version, setVersion] = useState(0);
  const [resolved, setResolved] = useState<{
    request: typeof request;
    version: number;
    state: RequestState<T>;
  }>();

  useEffect(() => {
    const controller = new AbortController();
    void request(controller.signal).then(
      (data) => {
        if (!controller.signal.aborted) {
          setResolved({ request, version, state: { data } });
        }
      },
      (error: unknown) => {
        if (!controller.signal.aborted) {
          setResolved({ request, version, state: { error } });
        }
      },
    );
    return () => {
      controller.abort();
    };
  }, [request, version]);

  const refresh = useCallback(() => {
    setVersion((value) => value + 1);
  }, []);

  const isFetching = resolved?.request !== request || resolved.version !== version;
  const isInitialLoading = resolved === undefined;
  const error = resolved?.state.error;

  return {
    data: resolved?.state.data,
    error,
    notFound: isNotFoundError(error),
    isInitialLoading,
    isFetching,
    refresh,
  };
}
