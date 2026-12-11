import { useMemo, useState } from 'react';

import {
    Combobox,
    ComboboxContent,
    ComboboxEmpty,
    ComboboxInput,
    ComboboxItem,
    ComboboxList,
} from '@/components/ui/combobox';
import { useRecordSearch } from '@/hooks/use-record-search';
import { type RecordOption, withChosenOption } from '@/lib/record-search';

export type { RecordOption };

interface Props {
    /** Client mode: the records to pick from, sent by the page and filtered here. */
    options?: RecordOption[];
    /** Server mode: a search endpoint (such as `/alpha/products/search`) asked as you type, in place of `options`. */
    searchUrl?: string;
    /** Server mode: the saved record, so its name shows before any search. */
    selectedOption?: RecordOption | null;
    /** Server mode: how a search result reads in the list and once chosen (`productOption`). Keep it stable. */
    toOption?: (option: RecordOption) => RecordOption;
    value: number | null;
    /** The chosen record's id, and the option as shown (`null` when cleared). */
    onChange: (value: number | null, option: RecordOption | null) => void;
    id?: string;
    placeholder?: string;
    emptyText?: string;
    disabled?: boolean;
    invalid?: boolean;
    className?: string;
    'aria-label'?: string;
}

const matches = (option: RecordOption, query: string) => {
    const needle = query.trim().toLocaleLowerCase();
    return [option.label, option.description ?? ''].some((text) => text.toLocaleLowerCase().includes(needle));
};

/**
 * A searchable picker for one record. Given `options`, it filters them by label and description as
 * you type; given a `searchUrl`, it asks the server instead and keeps the server's order.
 */
export function RecordPicker(props: Props) {
    return props.searchUrl ? <ServerPicker {...props} searchUrl={props.searchUrl} /> : <ClientPicker {...props} />;
}

function ClientPicker({ options = [], value, onChange, emptyText = 'Nothing found.', ...rest }: Props) {
    return (
        <Picker
            {...rest}
            items={options}
            chosen={options.find((option) => option.value === value) ?? null}
            onChoose={(option) => onChange(option?.value ?? null, option)}
            filter={matches}
            emptyText={emptyText}
        />
    );
}

function ServerPicker({
    searchUrl,
    selectedOption,
    toOption,
    value,
    onChange,
    emptyText = 'Nothing found.',
    ...rest
}: Props & { searchUrl: string }) {
    const [open, setOpen] = useState(false);
    const [term, setTerm] = useState('');
    const [picked, setPicked] = useState<RecordOption | null>(null);
    const search = useRecordSearch(searchUrl, term, open);
    const { loading, failed } = search;
    const results = useMemo(
        () => (toOption ? search.results.map(toOption) : search.results),
        [search.results, toOption],
    );

    const chosen =
        value === null
            ? null
            : ([picked, selectedOption].find((option) => option?.value === value) ??
              results.find((option) => option.value === value) ??
              null);

    return (
        <Picker
            {...rest}
            items={withChosenOption(results, chosen)}
            chosen={chosen}
            onChoose={(option) => {
                setPicked(option);
                onChange(option?.value ?? null, option);
            }}
            filter={null}
            onOpenChange={setOpen}
            // Only typing searches: the input refilled with the chosen name lists from the start again.
            onInputValueChange={(text, details) => setTerm(details.reason === 'input-change' ? text : '')}
            emptyText={loading ? 'Searching…' : failed ? 'Search failed. Try again.' : emptyText}
        />
    );
}

type PickerProps = Omit<Props, 'options' | 'searchUrl' | 'selectedOption' | 'value' | 'onChange'> & {
    items: RecordOption[];
    chosen: RecordOption | null;
    onChoose: (option: RecordOption | null) => void;
    filter: ((option: RecordOption, query: string) => boolean) | null;
    onOpenChange?: (open: boolean) => void;
    onInputValueChange?: (text: string, details: { reason: string }) => void;
};

function Picker({
    items,
    chosen,
    onChoose,
    filter,
    onOpenChange,
    onInputValueChange,
    id,
    placeholder = 'Search…',
    emptyText,
    disabled,
    invalid,
    className,
    'aria-label': ariaLabel,
}: PickerProps) {
    return (
        <Combobox
            items={items}
            value={chosen}
            onValueChange={(option) => onChoose(option ?? null)}
            itemToStringLabel={(option) => option.label}
            isItemEqualToValue={(option, selected) => option.value === selected.value}
            filter={filter}
            onOpenChange={onOpenChange}
            onInputValueChange={onInputValueChange}
            disabled={disabled}
        >
            <ComboboxInput
                id={id}
                placeholder={placeholder}
                aria-label={ariaLabel}
                aria-invalid={invalid || undefined}
                disabled={disabled}
                className={className}
                showClear={chosen !== null}
            />
            <ComboboxContent>
                <ComboboxEmpty>{emptyText}</ComboboxEmpty>
                <ComboboxList>
                    {(option: RecordOption) => (
                        <ComboboxItem key={option.value} value={option}>
                            <div className="grid leading-tight">
                                <span>{option.label}</span>
                                {option.description && (
                                    <span className="text-xs text-muted-foreground">{option.description}</span>
                                )}
                            </div>
                        </ComboboxItem>
                    )}
                </ComboboxList>
            </ComboboxContent>
        </Combobox>
    );
}
