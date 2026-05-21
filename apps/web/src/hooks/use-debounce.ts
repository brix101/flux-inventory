import * as React from "react";

export function useDebounce<T>(value: T, delay: number): T {
  const [debouncedValue, setDebouncedValue] = React.useState<T>(value);

  React.useEffect(() => {
    const timer = setTimeout(() => {
      setDebouncedValue(value);
    }, delay);

    return () => {
      clearTimeout(timer);
    };
  }, [value, delay]);

  return debouncedValue;
}

export function useDebouncedAsyncCallback<TArgs extends unknown[], TResult>(
  callback: (...args: TArgs) => Promise<TResult>,
  delay: number,
) {
  const timeoutRef = React.useRef<ReturnType<typeof setTimeout> | null>(null);
  const callbackRef = React.useRef(callback);
  const pendingRejectRef = React.useRef<((reason?: unknown) => void) | null>(null);

  React.useEffect(() => {
    callbackRef.current = callback;
  }, [callback]);

  React.useEffect(
    () => () => {
      if (timeoutRef.current) {
        clearTimeout(timeoutRef.current);
      }

      if (pendingRejectRef.current) {
        pendingRejectRef.current(new Error("Debounced callback was cancelled."));
      }
    },
    [],
  );

  return React.useCallback(
    (...args: TArgs): Promise<TResult> => {
      if (timeoutRef.current) {
        clearTimeout(timeoutRef.current);
      }

      if (pendingRejectRef.current) {
        pendingRejectRef.current(new Error("Debounced callback was cancelled."));
      }

      return new Promise((resolve, reject) => {
        pendingRejectRef.current = reject;

        timeoutRef.current = setTimeout(async () => {
          pendingRejectRef.current = null;
          try {
            resolve(await callbackRef.current(...args));
          } catch (error) {
            reject(error);
          }
        }, delay);
      });
    },
    [delay],
  );
}
