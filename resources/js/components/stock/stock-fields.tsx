import { RecordPicker, type RecordOption } from '@/components/fields/record-picker';
import { Field, FieldDescription, FieldError, FieldLabel } from '@/components/ui/field';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { Textarea } from '@/components/ui/textarea';
import { useRecordSearch } from '@/hooks/use-record-search';
import type { StockLocation, StockPreset, StockProduct } from '@/types/stock';

/** Quantities stay below 10^11 (11 digits, a point, 3 decimals); the server refuses more. */
export const QUANTITY_MAX_LENGTH = 15;

/** Unit prices stay below 10^10 (10 digits, a point, 4 decimals). */
export const PRICE_MAX_LENGTH = 15;

/** The stock pickers' search: Stocked products shown here, not archived. */
export function stockSearchUrl(companyCode: string): string {
    return `/${companyCode}/products/search?stocked=1`;
}

/**
 * The picked product with its units (stock unit, purchase unit), asked from the stock search by id, or `null` while
 * none is picked or the answer is on its way.
 */
export function useStockProduct(companyCode: string, productId: number | null): StockProduct | null {
    const url = productId === null ? undefined : `${stockSearchUrl(companyCode)}&id=${productId}`;
    const { results } = useRecordSearch(url, '', productId !== null);
    const found = (results as StockProduct[]).find((option) => option.value === productId);

    return found ?? null;
}

export function ProductField({
    companyCode,
    value,
    selected,
    onChange,
    error,
}: {
    companyCode: string;
    value: number | null;
    /** The preset product, so its name shows before any search. */
    selected: RecordOption | null;
    onChange: (value: number | null) => void;
    error?: string;
}) {
    return (
        <Field data-invalid={!!error}>
            <FieldLabel htmlFor="stock-product">Product</FieldLabel>
            <RecordPicker
                id="stock-product"
                searchUrl={stockSearchUrl(companyCode)}
                selectedOption={selected}
                value={value}
                onChange={onChange}
                placeholder="Search name or SKU…"
                emptyText="No stocked product found."
                invalid={!!error}
            />
            <FieldError>{error}</FieldError>
        </Field>
    );
}

export function LocationField({
    id,
    label,
    locations,
    value,
    onChange,
    error,
}: {
    id: string;
    label: string;
    /** This company's active locations. */
    locations: StockLocation[];
    value: number | null;
    onChange: (value: number | null) => void;
    error?: string;
}) {
    return (
        <Field data-invalid={!!error}>
            <FieldLabel htmlFor={id}>{label}</FieldLabel>
            <NativeSelect
                id={id}
                value={value === null ? '' : String(value)}
                onChange={(event) => onChange(event.target.value === '' ? null : Number(event.target.value))}
                aria-invalid={!!error}
            >
                <NativeSelectOption value="">Choose a location…</NativeSelectOption>
                {locations.map((location) => (
                    <NativeSelectOption key={location.id} value={location.id}>
                        {location.name}
                    </NativeSelectOption>
                ))}
            </NativeSelect>
            <FieldError>{error}</FieldError>
        </Field>
    );
}

/**
 * The picked product's stock unit: from the stock search, else the row's own unit when the product is still the row's
 * (an archived or hidden product's leftover stock, which the search leaves out).
 */
export function stockUnitOf(
    product: StockProduct | null,
    preset: StockPreset,
    productId: number | null,
): string | undefined {
    if (product) return product.stockUnit;
    return preset.product !== null && preset.product.value === productId ? (preset.unit ?? undefined) : undefined;
}

/** The company's main location ("WH/Stock"), where a receipt or adjustment starts when no row chose one. */
export function mainLocationId(locations: StockLocation[]): number | null {
    return locations.find((location) => location.isMain)?.id ?? locations[0]?.id ?? null;
}

/** The longest note the server keeps. */
export const NOTE_LIMIT = 1000;

export function NoteField({
    id,
    value,
    onChange,
    error,
    required = false,
    description,
}: {
    id: string;
    value: string;
    onChange: (value: string) => void;
    error?: string;
    required?: boolean;
    /** Why the note is asked for. */
    description?: string;
}) {
    return (
        <Field data-invalid={!!error}>
            <FieldLabel htmlFor={id}>Note{required ? '' : ' (optional)'}</FieldLabel>
            <Textarea
                id={id}
                value={value}
                maxLength={NOTE_LIMIT}
                rows={2}
                onChange={(event) => onChange(event.target.value)}
                aria-invalid={!!error}
                required={required}
            />
            {description && <FieldDescription>{description}</FieldDescription>}
            <FieldError>{error}</FieldError>
        </Field>
    );
}
