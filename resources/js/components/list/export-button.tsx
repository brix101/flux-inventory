import { DownloadIcon } from 'lucide-react';
import { useState } from 'react';
import { toast } from 'sonner';

import { Button } from '@/components/ui/button';
import { Spinner } from '@/components/ui/spinner';
import { useCan } from '@/hooks/use-can';
import { exportErrorMessage, exportUrl, FALLBACK_FILE_NAME, fileNameFrom } from '@/lib/export';
import type { ListQuery } from '@/types/list';

interface Props {
    /** The list's path, like `/alpha/products`; the export is `{path}/export`. */
    path: string;
    /** The list's current search, filters, sort and group by (the page is dropped). */
    filters: ListQuery;
}

/**
 * Downloads the list as an Excel file with the filters on screen, for people with `data:export`.
 * A `fetch` rather than a link, so a refusal shows as a toast instead of leaving the page, and a
 * signed-out request gets a 401 instead of becoming the next login's landing page.
 */
export function ExportButton({ path, filters }: Props) {
    const can = useCan();
    const [exporting, setExporting] = useState(false);

    if (!can('data:export')) return null;

    const download = async () => {
        setExporting(true);
        try {
            const response = await fetch(exportUrl(path, filters), {
                headers: { Accept: 'application/json' },
                credentials: 'same-origin',
            });
            if (!response.ok) {
                const body: unknown = await response.json().catch(() => null);
                toast.error(exportErrorMessage(response.status, body));
                return;
            }
            const name = fileNameFrom(response.headers.get('Content-Disposition')) ?? FALLBACK_FILE_NAME;
            saveFile(await response.blob(), name);
        } catch {
            toast.error(exportErrorMessage(0, null));
        } finally {
            setExporting(false);
        }
    };

    return (
        <Button variant="outline" onClick={download} disabled={exporting}>
            {exporting ? <Spinner aria-hidden="true" /> : <DownloadIcon />}
            {exporting ? 'Exporting…' : 'Export'}
        </Button>
    );
}

function saveFile(blob: Blob, name: string) {
    const url = URL.createObjectURL(blob);
    const link = document.createElement('a');
    link.href = url;
    link.download = name;
    document.body.append(link);
    link.click();
    link.remove();
    // Revoked on the next tick: some browsers start the download only after the click returns.
    setTimeout(() => URL.revokeObjectURL(url), 0);
}
