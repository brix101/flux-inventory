import {
    Combobox,
    ComboboxContent,
    ComboboxEmpty,
    ComboboxInput,
    ComboboxItem,
    ComboboxList,
} from '@/components/ui/combobox';

export interface RecordOption {
    value: number;
    label: string;
    /** A second line, such as an email or a SKU. */
    description?: string;
}

interface Props {
    /** The records to pick from, sent by the page. Server search comes with products (Sprint 5). */
    options: RecordOption[];
    value: number | null;
    onChange: (value: number | null) => void;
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

/** A searchable picker for one record, filtering by label and description as you type. */
export function RecordPicker({
    options,
    value,
    onChange,
    id,
    placeholder = 'Search…',
    emptyText = 'Nothing found.',
    disabled,
    invalid,
    className,
    'aria-label': ariaLabel,
}: Props) {
    return (
        <Combobox
            items={options}
            value={options.find((option) => option.value === value) ?? null}
            onValueChange={(option) => onChange(option?.value ?? null)}
            itemToStringLabel={(option) => option.label}
            isItemEqualToValue={(option, selected) => option.value === selected.value}
            filter={matches}
            disabled={disabled}
        >
            <ComboboxInput
                id={id}
                placeholder={placeholder}
                aria-label={ariaLabel}
                aria-invalid={invalid || undefined}
                disabled={disabled}
                className={className}
                showClear={value !== null}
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
