import { useEffect, useState } from 'react';

import { useCompany } from './use-company';
import type { NoteRecordType, RecordViewer } from '@/types/notes';

interface RecordViewers {
    viewers: RecordViewer[];
    loading: boolean;
    failed: boolean;
}

/** The answer for one URL, so an answer for another record is never shown. */
interface Answer extends RecordViewers {
    key: string;
}

const IDLE: RecordViewers = { viewers: [], loading: false, failed: false };
const WAITING: RecordViewers = { viewers: [], loading: true, failed: false };
const NO_ANSWER: Answer = { key: '', ...IDLE };

/** The endpoint listing a record's viewers in a company, such as `/alpha/record-viewers?type=product&id=12`. */
export function recordViewersUrl(companyCode: string, type: NoteRecordType, id: number): string {
    const query = new URLSearchParams({ type, id: String(id) });

    return `/${companyCode}/record-viewers?${query.toString()}`;
}

/**
 * This company's members who can view the record, by name: who the `@` picker and Ask to check
 * offer (the server refuses anyone else). Fetched once per record while `enabled`, for example
 * when the note box or the dialog opens; the list includes the user themselves.
 */
export function useRecordViewers(type: NoteRecordType, id: number, enabled = true): RecordViewers {
    const company = useCompany();
    const [answer, setAnswer] = useState<Answer>(NO_ANSWER);
    const key = enabled ? recordViewersUrl(company.code, type, id) : '';

    useEffect(() => {
        if (key === '') {
            return;
        }

        const controller = new AbortController();
        void (async () => {
            try {
                // JSON, so a signed-out user gets a 401 instead of the login page.
                const response = await fetch(key, {
                    headers: { Accept: 'application/json' },
                    credentials: 'same-origin',
                    signal: controller.signal,
                });
                if (!response.ok) {
                    throw new Error(`Loading the record's viewers failed with ${response.status}`);
                }
                const viewers = (await response.json()) as RecordViewer[];
                setAnswer({ key, viewers, loading: false, failed: false });
            } catch {
                if (!controller.signal.aborted) {
                    setAnswer({ key, viewers: [], loading: false, failed: true });
                }
            }
        })();

        return () => controller.abort();
    }, [key]);

    if (key === '') {
        return IDLE;
    }

    return answer.key === key ? answer : WAITING;
}
