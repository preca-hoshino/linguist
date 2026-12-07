import { useEffect, useState } from "react";

type RequestState<T> = { data: T; error?: never } | { data?: never; error: unknown };

export function useCatalogRequest<T>(request: (signal: AbortSignal) => Promise<T>, version = 0) {
  const [result, setResult] = useState<{ request: typeof request; version: number; state: RequestState<T> }>();
  useEffect(() => {
    const controller = new AbortController();
    void request(controller.signal).then(
      (data) => {
        if (!controller.signal.aborted) setResult({ request, version, state: { data } });
      },
      (error: unknown) => {
        if (!controller.signal.aborted) setResult({ request, version, state: { error } });
      },
    );
    return () => {
      controller.abort();
    };
  }, [request, version]);
  return result?.request === request && result.version === version ? result.state : undefined;
}

export interface CatalogQueryResult<T> {
  data: T | undefined;
  error: unknown;
  isInitialLoading: boolean;
  isFetching: boolean;
}

/**
 * Retains previous data across refetches so list views do not flash full-page skeletons.
 */
export function useCatalogQuery<T>(
  request: (signal: AbortSignal) => Promise<T>,
  version = 0,
): CatalogQueryResult<T> {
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

  const isFetching = resolved?.request !== request || resolved.version !== version;
  const isInitialLoading = resolved === undefined;

  return {
    data: resolved?.state.data,
    error: resolved?.state.error,
    isInitialLoading,
    isFetching,
  };
}
