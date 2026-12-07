import { useEffect, useState } from 'react';

import { recordSearchUrl, type RecordOption } from '@/lib/record-search';

const DEBOUNCE_MS = 300;

interface RecordSearch {
    results: RecordOption[];
    loading: boolean;
    failed: boolean;
}

/** The results of one search, keyed by its URL, so results for another term or URL are never shown. */
interface Answer extends RecordSearch {
    key: string;
}

const IDLE: RecordSearch = { results: [], loading: false, failed: false };
const WAITING: RecordSearch = { results: [], loading: true, failed: false };
const NO_ANSWER: Answer = { key: '', ...IDLE };

/**
 * Asks a search endpoint (such as `/alpha/products/search`) for records matching `term`, 300 ms
 * after the last change, cancelling the earlier request. Nothing is fetched while `enabled` is false.
 * Until the answer for the current term arrives it reports loading with no results, so neither
 * "Nothing found." nor the previous term's results show in the meantime.
 */
export function useRecordSearch(url: string | undefined, term: string, enabled = true): RecordSearch {
    const [answer, setAnswer] = useState<Answer>(NO_ANSWER);
    const active = url !== undefined && enabled;
    const key = active ? recordSearchUrl(url, term) : '';

    // Turned off: forget the last answer, so turning it back on never shows it.
    if (!active && answer !== NO_ANSWER) {
        setAnswer(NO_ANSWER);
    }

    useEffect(() => {
        if (key === '') {
            return;
        }

        const controller = new AbortController();
        const timer = window.setTimeout(async () => {
            try {
                // JSON, so a signed-out user gets a 401 instead of the login page.
                const response = await fetch(key, {
                    headers: { Accept: 'application/json' },
                    credentials: 'same-origin',
                    signal: controller.signal,
                });
                if (!response.ok) {
                    throw new Error(`Search failed with ${response.status}`);
                }
                const results = (await response.json()) as RecordOption[];
                setAnswer({ key, results, loading: false, failed: false });
            } catch {
                if (!controller.signal.aborted) {
                    setAnswer({ key, results: [], loading: false, failed: true });
                }
            }
        }, DEBOUNCE_MS);

        return () => {
            window.clearTimeout(timer);
            controller.abort();
        };
    }, [key]);

    if (!active) {
        return IDLE;
    }

    return answer.key === key ? answer : WAITING;
}
