import { CircleAlertIcon } from 'lucide-react';
import { useEffect, useRef, useState, type ReactNode } from 'react';

import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { firstTabWithErrors, shownTab, type TabState } from '@/lib/record-tabs';

export interface RecordTab extends TabState {
    /** The card's title. */
    label: string;
    /** The part has unsaved changes. */
    dirty: boolean;
    content: ReactNode;
}

/**
 * The shown tab of a record page's parts. It lives in the record component (keyed by record id),
 * so it survives partial reloads and saves, and a fresh visit or the record arrows start on the
 * first tab. Call `saved()` when a Save finished: a part with errors then opens its tab.
 */
export function useRecordTabs(tabs: readonly TabState[]) {
    const [chosen, setChosen] = useState<string | null>(null);
    const [saves, setSaves] = useState(0);
    const handled = useRef(0);
    const errorTab = firstTabWithErrors(tabs);

    useEffect(() => {
        if (saves === handled.current) return;
        handled.current = saves;
        if (errorTab !== null) setChosen(errorTab);
    }, [saves, errorTab]);

    return {
        value: shownTab(tabs, chosen),
        onValueChange: (value: string) => setChosen(value),
        saved: () => setSaves((count) => count + 1),
    };
}

interface Props {
    tabs: RecordTab[];
    value: string | null;
    onValueChange: (value: string) => void;
}

/**
 * The parts of a record page as tabs, each marked when it has unsaved changes or errors. Hidden
 * panels stay mounted, so the header's Save and the unsaved-changes guard cover every part. A
 * page with one part shows its card alone.
 */
export function RecordTabs({ tabs, value, onValueChange }: Props) {
    if (tabs.length === 1) return <>{tabs[0].content}</>;

    return (
        <Tabs value={value} onValueChange={(next) => onValueChange(String(next))} className="min-w-0 gap-3">
            <TabsList variant="line" className="max-w-full flex-wrap justify-start group-data-horizontal/tabs:h-auto">
                {tabs.map((tab) => (
                    <TabsTrigger key={tab.value} value={tab.value} className="h-8 flex-none px-3">
                        {tab.label}
                        <TabMarker dirty={tab.dirty} invalid={tab.invalid} />
                    </TabsTrigger>
                ))}
            </TabsList>
            {tabs.map((tab) => (
                <TabsContent key={tab.value} value={tab.value} keepMounted className="flex min-w-0 flex-col gap-4">
                    {tab.content}
                </TabsContent>
            ))}
        </Tabs>
    );
}

function TabMarker({ dirty, invalid }: { dirty: boolean; invalid: boolean }) {
    if (invalid) {
        return (
            <>
                <CircleAlertIcon className="size-3.5 text-destructive" aria-hidden="true" />
                <span className="sr-only">(has errors)</span>
            </>
        );
    }
    if (dirty) {
        return (
            <>
                <span className="size-1.5 rounded-full bg-primary" aria-hidden="true" />
                <span className="sr-only">(unsaved changes)</span>
            </>
        );
    }
    return null;
}
