import { ListFilterIcon, SearchIcon, XIcon } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';

import { RecordPicker, type RecordOption } from '@/components/fields/record-picker';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Field, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { InputGroup, InputGroupAddon, InputGroupInput } from '@/components/ui/input-group';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import {
    chipValue,
    clearFilter,
    filterKeys,
    isFilterActive,
    isFilterOffered,
    queryText as text,
} from '@/lib/list-filters';
import { isDifferentSearch } from '@/lib/list-query';
import type { FilterDefinition, FilterOption, ListQuery } from '@/types/list';

interface Props {
    /** The list's current query (from the server's `filters` prop). */
    query: ListQuery;
    onChange: (changes: ListQuery) => void;
    filters: FilterDefinition[];
    /** Placeholder of the search box; leave out for a list without search. */
    searchPlaceholder?: string;
    /** The fields the list can be grouped by (`group_by`); leave out for a list without Group by. */
    groupBy?: FilterOption[];
}

const SEARCH_DELAY_MS = 300;

/** Debounced search, filter chips with ×, "+ Filter" for the filters not in use yet, and an optional "Group by" select. */
export function ListToolbar({ query, onChange, filters, searchPlaceholder, groupBy }: Props) {
    const active = filters.filter((filter) => isFilterActive(filter, query));
    const available = filters.filter((filter) => !isFilterActive(filter, query) && isFilterOffered(filter));
    const hasSearch = searchPlaceholder !== undefined;
    const anything = active.length > 0 || (hasSearch && text(query.search) !== '');

    const clearAll = () =>
        onChange(
            Object.fromEntries(
                [...(hasSearch ? ['search'] : []), ...filters.flatMap(filterKeys)].map((key) => [key, null]),
            ),
        );

    return (
        <div className="flex flex-wrap items-center gap-2">
            {hasSearch && <SearchBox value={text(query.search)} placeholder={searchPlaceholder} onSearch={onChange} />}
            {active.map((filter) => (
                <Badge
                    key={filter.key}
                    variant="secondary"
                    className="h-8 gap-1 rounded-lg pr-1 pl-2.5 text-sm font-normal"
                >
                    <span className="text-muted-foreground">{filter.label}:</span>
                    <span>{chipValue(filter, query)}</span>
                    <Button
                        variant="ghost"
                        size="icon-xs"
                        aria-label={`Remove filter ${filter.label}`}
                        onClick={() => onChange(clearFilter(filter))}
                    >
                        <XIcon />
                    </Button>
                </Badge>
            ))}
            {available.length > 0 && <AddFilter filters={available} onChange={onChange} />}
            {anything && (
                <Button variant="ghost" onClick={clearAll}>
                    Clear filters
                </Button>
            )}
            {groupBy && groupBy.length > 0 && (
                <GroupBySelect options={groupBy} value={text(query.group_by)} onChange={onChange} />
            )}
        </div>
    );
}

function SearchBox({
    value,
    placeholder,
    onSearch,
}: {
    value: string;
    placeholder: string | undefined;
    onSearch: (changes: ListQuery) => void;
}) {
    const [term, setTerm] = useState(value);
    const sent = useRef(value);

    // Follow the URL only when it changed elsewhere (Clear filters, the back button). The answer to
    // our own search carries the term we sent, and the user may have typed more since.
    useEffect(() => {
        if (isDifferentSearch(value, sent.current)) {
            sent.current = value;
            setTerm(value);
        }
    }, [value]);

    useEffect(() => {
        if (!isDifferentSearch(term, sent.current)) return;
        const timer = setTimeout(() => {
            sent.current = term;
            onSearch({ search: term });
        }, SEARCH_DELAY_MS);
        return () => clearTimeout(timer);
    }, [term, onSearch]);

    return (
        <InputGroup className="w-full sm:w-64">
            <InputGroupAddon>
                <SearchIcon />
            </InputGroupAddon>
            <InputGroupInput
                type="search"
                aria-label="Search"
                placeholder={placeholder}
                value={term}
                onChange={(event) => setTerm(event.target.value)}
            />
        </InputGroup>
    );
}

function GroupBySelect({
    options,
    value,
    onChange,
}: {
    options: FilterOption[];
    value: string;
    onChange: (changes: ListQuery) => void;
}) {
    return (
        <label className="flex items-center gap-2 text-sm text-muted-foreground sm:ml-auto">
            Group by
            <NativeSelect value={value} onChange={(event) => onChange({ group_by: event.target.value || null })}>
                <NativeSelectOption value="">None</NativeSelectOption>
                {options.map((option) => (
                    <NativeSelectOption key={option.value} value={option.value}>
                        {option.label}
                    </NativeSelectOption>
                ))}
            </NativeSelect>
        </label>
    );
}

function AddFilter({ filters, onChange }: { filters: FilterDefinition[]; onChange: (changes: ListQuery) => void }) {
    const [open, setOpen] = useState(false);
    const [key, setKey] = useState(filters[0]?.key ?? '');
    const [value, setValue] = useState('');
    const [from, setFrom] = useState('');
    const [to, setTo] = useState('');
    const [record, setRecord] = useState<RecordOption | null>(null);
    const filter = filters.find((item) => item.key === key) ?? filters[0];

    const reset = (next: string) => {
        setKey(next);
        setValue('');
        setFrom('');
        setTo('');
        setRecord(null);
    };

    const apply = (event: React.FormEvent) => {
        event.preventDefault();
        if (!filter) return;
        if (filter.type === 'select') onChange({ [filter.key]: value });
        else if (filter.type === 'record') onChange({ [filter.key]: record === null ? null : String(record.value) });
        else onChange({ [filter.fromKey]: from, [filter.toKey]: to });
        setOpen(false);
        reset(filters[0]?.key ?? '');
    };

    const ready =
        filter?.type === 'select'
            ? value !== ''
            : filter?.type === 'record'
              ? record !== null
              : from !== '' || to !== '';

    return (
        <Popover open={open} onOpenChange={setOpen}>
            <PopoverTrigger render={<Button variant="outline" />}>
                <ListFilterIcon />
                Filter
            </PopoverTrigger>
            <PopoverContent align="start">
                <form onSubmit={apply} className="grid gap-3">
                    <Field>
                        <FieldLabel htmlFor="list-filter">Filter by</FieldLabel>
                        <NativeSelect
                            id="list-filter"
                            value={filter?.key}
                            onChange={(event) => reset(event.target.value)}
                        >
                            {filters.map((item) => (
                                <NativeSelectOption key={item.key} value={item.key}>
                                    {item.label}
                                </NativeSelectOption>
                            ))}
                        </NativeSelect>
                    </Field>
                    {filter?.type === 'select' && (
                        <Field>
                            <FieldLabel htmlFor="list-filter-value">{filter.label}</FieldLabel>
                            <NativeSelect
                                id="list-filter-value"
                                value={value}
                                onChange={(event) => setValue(event.target.value)}
                            >
                                <NativeSelectOption value="">Choose…</NativeSelectOption>
                                {filter.options.map((option) => (
                                    <NativeSelectOption key={option.value} value={option.value}>
                                        {option.label}
                                    </NativeSelectOption>
                                ))}
                            </NativeSelect>
                        </Field>
                    )}
                    {filter?.type === 'record' && filter.searchUrl && (
                        <Field>
                            <FieldLabel htmlFor="list-filter-record">{filter.label}</FieldLabel>
                            <RecordPicker
                                id="list-filter-record"
                                searchUrl={filter.searchUrl}
                                value={record?.value ?? null}
                                selectedOption={record}
                                onChange={(_, option) => setRecord(option)}
                            />
                        </Field>
                    )}
                    {filter?.type === 'date-range' && (
                        <div className="grid grid-cols-2 gap-2">
                            <Field>
                                <FieldLabel htmlFor="list-filter-from">From</FieldLabel>
                                <Input
                                    id="list-filter-from"
                                    type="date"
                                    value={from}
                                    max={to || undefined}
                                    onChange={(event) => setFrom(event.target.value)}
                                />
                            </Field>
                            <Field>
                                <FieldLabel htmlFor="list-filter-to">To</FieldLabel>
                                <Input
                                    id="list-filter-to"
                                    type="date"
                                    value={to}
                                    min={from || undefined}
                                    onChange={(event) => setTo(event.target.value)}
                                />
                            </Field>
                        </div>
                    )}
                    <Button type="submit" size="sm" disabled={!ready}>
                        Apply
                    </Button>
                </form>
            </PopoverContent>
        </Popover>
    );
}
