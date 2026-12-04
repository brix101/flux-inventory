import { Link, router } from '@inertiajs/react';
import { useState } from 'react';

import { EntryRow } from '@/components/history-panel';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from '@/components/ui/card';
import { Field, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { AppLayout } from '@/layouts/app-layout';
import { countEntries, eventLabels, recordLabels } from '@/lib/history';
import type { Company, HistoryEntry } from '@/types';

interface Filters {
    user: number | null;
    event: string | null;
    record_type: string | null;
    from: string | null;
    to: string | null;
}

/** A cursor page: previous and next only, no total. */
interface Page<T> {
    data: T[];
    prev_page_url: string | null;
    next_page_url: string | null;
}

interface Props {
    company: Company;
    entries: Page<HistoryEntry>;
    filters: Filters;
    users: { value: string; label: string }[];
    events: string[];
    recordTypes: string[];
}

export default function AuditLog({ company, entries, filters, users, events, recordTypes }: Props) {
    const [form, setForm] = useState({
        user: filters.user ? String(filters.user) : '',
        event: filters.event ?? '',
        record_type: filters.record_type ?? '',
        from: filters.from ?? '',
        to: filters.to ?? '',
    });
    const url = `/${company.code}/settings/audit`;
    const set = (key: keyof typeof form) => (event: React.ChangeEvent<HTMLInputElement | HTMLSelectElement>) =>
        setForm((current) => ({ ...current, [key]: event.target.value }));

    const apply = (event: React.FormEvent) => {
        event.preventDefault();
        router.get(url, Object.fromEntries(Object.entries(form).filter(([, value]) => value !== '')), {
            preserveState: true,
        });
    };

    return (
        <AppLayout title="Audit log">
            <Card>
                <CardHeader>
                    <CardTitle>Audit log of {company.name}</CardTitle>
                    <CardDescription>
                        Every change in this company, newest first. Entries can't be edited.
                    </CardDescription>
                </CardHeader>
                <CardContent>
                    <form onSubmit={apply} className="grid gap-3 sm:grid-cols-2 lg:grid-cols-6 lg:items-end">
                        <Field>
                            <FieldLabel htmlFor="user">User</FieldLabel>
                            <NativeSelect id="user" value={form.user} onChange={set('user')}>
                                <NativeSelectOption value="">Anyone</NativeSelectOption>
                                {users.map((user) => (
                                    <NativeSelectOption key={user.value} value={user.value}>
                                        {user.label}
                                    </NativeSelectOption>
                                ))}
                            </NativeSelect>
                        </Field>
                        <Field>
                            <FieldLabel htmlFor="event">Event</FieldLabel>
                            <NativeSelect id="event" value={form.event} onChange={set('event')}>
                                <NativeSelectOption value="">Any</NativeSelectOption>
                                {events.map((event) => (
                                    <NativeSelectOption key={event} value={event}>
                                        {eventLabels[event] ?? event}
                                    </NativeSelectOption>
                                ))}
                            </NativeSelect>
                        </Field>
                        <Field>
                            <FieldLabel htmlFor="record_type">Record</FieldLabel>
                            <NativeSelect id="record_type" value={form.record_type} onChange={set('record_type')}>
                                <NativeSelectOption value="">Any</NativeSelectOption>
                                {recordTypes.map((type) => (
                                    <NativeSelectOption key={type} value={type}>
                                        {recordLabels[type] ?? type}
                                    </NativeSelectOption>
                                ))}
                            </NativeSelect>
                        </Field>
                        <Field>
                            <FieldLabel htmlFor="from">From</FieldLabel>
                            <Input id="from" type="date" value={form.from} onChange={set('from')} />
                        </Field>
                        <Field>
                            <FieldLabel htmlFor="to">To</FieldLabel>
                            <Input id="to" type="date" value={form.to} onChange={set('to')} />
                        </Field>
                        <div className="flex gap-2">
                            <Button type="submit">Filter</Button>
                            <Button variant="ghost" render={<Link href={url} />}>
                                Clear
                            </Button>
                        </div>
                    </form>
                </CardContent>
            </Card>

            <Card>
                <CardHeader>
                    <CardDescription>
                        {entries.data.length === 0 ? 'No entries' : `${countEntries(entries.data.length)} on this page`}
                    </CardDescription>
                </CardHeader>
                <CardContent className="flex flex-col gap-5">
                    {entries.data.length === 0 && (
                        <p className="text-sm text-muted-foreground">No entries match these filters.</p>
                    )}
                    {entries.data.map((entry) => (
                        <EntryRow key={entry.id} entry={entry} timeZone={company.timezone} showRecord />
                    ))}
                </CardContent>
                {(entries.prev_page_url || entries.next_page_url) && (
                    <CardFooter className="justify-between text-sm text-muted-foreground">
                        <Button
                            variant="outline"
                            size="sm"
                            disabled={!entries.prev_page_url}
                            render={entries.prev_page_url ? <Link href={entries.prev_page_url} /> : undefined}
                        >
                            Previous
                        </Button>
                        <span>Newest first</span>
                        <Button
                            variant="outline"
                            size="sm"
                            disabled={!entries.next_page_url}
                            render={entries.next_page_url ? <Link href={entries.next_page_url} /> : undefined}
                        >
                            Next
                        </Button>
                    </CardFooter>
                )}
            </Card>
        </AppLayout>
    );
}
