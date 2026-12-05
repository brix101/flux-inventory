import { router, useForm, usePage } from '@inertiajs/react';
import { useState } from 'react';
import { toast } from 'sonner';

import { useConfirm } from '@/components/confirm-dialog';
import { MoneyInput } from '@/components/fields/money-input';
import { QuantityInput } from '@/components/fields/quantity-input';
import { RecordPicker } from '@/components/fields/record-picker';
import { HistoryPanel } from '@/components/history-panel';
import { RecordHeader } from '@/components/record/record-header';
import { RecordPage } from '@/components/record/record-page';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from '@/components/ui/card';
import { Field, FieldDescription, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { Textarea } from '@/components/ui/textarea';
import { useUnsavedChanges } from '@/hooks/use-unsaved-changes';
import { AppLayout } from '@/layouts/app-layout';
import { formatMoney, sameAmount } from '@/lib/money';
import type { Company, HistoryEntry, SharedProps } from '@/types';
import type {
    CategoryOption,
    CompanySettings,
    ProductAbilities,
    ProductDetail,
    ProductType,
    UnitOption,
} from '@/types/catalog';

interface Props {
    company: Company;
    product: ProductDetail | null;
    settings: CompanySettings | null;
    units: UnitOption[];
    categories: CategoryOption[];
    can: ProductAbilities;
    history?: HistoryEntry[];
}

interface ProductData {
    name: string;
    sku: string;
    barcode: string;
    category_id: number | null;
    product_type: ProductType;
    unit_category_id: number;
    stock_unit_id: number;
    purchase_unit_id: number;
    description: string;
    sale_price: string;
    owner_company_id: number | null;
}

interface SettingsData {
    average_cost: string;
    sale_price: string;
    reorder_level: string;
    purchase_unit_id: number | null;
}

const PRODUCT_FORM = 'product-form';
const SETTINGS_FORM = 'settings-form';

const showError = (errors: Record<string, string>) => toast.error(Object.values(errors)[0]);

/** The unit categories in the order of the units (Count, Weight, Volume, Length). */
function unitCategories(units: UnitOption[]) {
    const seen = new Map<number, string>();
    units.forEach((unit) => seen.set(unit.unitCategoryId, unit.unitCategoryName));
    return [...seen].map(([id, name]) => ({ id, name }));
}

function referenceUnit(units: UnitOption[], unitCategoryId: number) {
    const inCategory = units.filter((unit) => unit.unitCategoryId === unitCategoryId);
    return (inCategory.find((unit) => unit.isReference) ?? inCategory[0])?.id ?? 0;
}

function unitLabel(unit: UnitOption) {
    return unit.isReference ? unit.name : `${unit.name} (${unit.factor} × reference)`;
}

/** "Beta Supply also uses this product.", for the confirm before a change every company sees. */
function usedByText(usedBy: ProductDetail['usedBy']) {
    const names = usedBy.map((company) => company.name);
    const list = names.length > 1 ? `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}` : names[0];
    return `${list} also ${names.length > 1 ? 'use' : 'uses'} this product.`;
}

/** The shared price as this company reads it: the price used here only when the currency matches. */
function sharedPriceHere(product: ProductDetail, company: Company) {
    return product.salePrice !== null && product.priceCurrency === company.currency ? product.salePrice : null;
}

export default function ProductForm(props: Props) {
    const { company, product, settings, can } = props;
    const base = `/${company.code}/products`;
    const title = product ? product.name : 'New product';

    return (
        <AppLayout title={title} breadcrumbs={[{ label: title }]}>
            <RecordPage
                header={
                    <RecordHeader
                        title={title}
                        description={
                            product && <ProductStatus product={product} settings={settings} company={company} />
                        }
                        actions={
                            <>
                                {product && can.hide && settings && (
                                    <HideToggle
                                        url={`${base}/${product.id}/company-archive`}
                                        {...{ product, settings, company }}
                                    />
                                )}
                                {product && can.editCatalog && (
                                    <ArchiveToggle url={`${base}/${product.id}/archive`} product={product} />
                                )}
                            </>
                        }
                    />
                }
                aside={product && <HistoryPanel history={props.history} timeZone={company.timezone} />}
            >
                <Forms {...props} base={base} />
            </RecordPage>
        </AppLayout>
    );
}

function Forms(props: Props & { base: string }) {
    const { product, settings, can } = props;
    const productForm = useProductForm(props);
    const settingsForm = useSettingsForm(settings);
    useUnsavedChanges(productForm.isDirty || settingsForm.isDirty);

    return (
        <>
            <ProductCard {...props} form={productForm} editable={product ? can.editCatalog : can.create} />
            {product && settings && (
                <SettingsCard {...props} product={product} form={settingsForm} editable={can.editSettings} />
            )}
        </>
    );
}

function useProductForm({ product, units }: Props) {
    const stockUnit = units.find((unit) => unit.id === product?.stockUnitId);
    const unitCategoryId = stockUnit?.unitCategoryId ?? units[0]?.unitCategoryId ?? 0;
    const reference = referenceUnit(units, unitCategoryId);

    return useForm<ProductData>({
        name: product?.name ?? '',
        sku: product?.sku ?? '',
        barcode: product?.barcode ?? '',
        category_id: product?.categoryId ?? null,
        product_type: product?.type ?? 'stocked',
        unit_category_id: unitCategoryId,
        stock_unit_id: product?.stockUnitId ?? reference,
        purchase_unit_id: product?.purchaseUnitId ?? reference,
        description: product?.description ?? '',
        sale_price: product?.salePrice ?? '',
        owner_company_id: product?.ownerCompany.id ?? null,
    });
}

function useSettingsForm(settings: CompanySettings | null) {
    return useForm<SettingsData>({
        average_cost: settings?.averageCost ?? '',
        sale_price: settings?.salePrice ?? '',
        reorder_level: settings?.reorderLevel ?? '',
        purchase_unit_id: settings?.purchaseUnitId ?? null,
    });
}

type ProductFormHandle = ReturnType<typeof useProductForm>;
type SettingsFormHandle = ReturnType<typeof useSettingsForm>;

function ProductCard({
    company,
    product,
    units,
    categories,
    can,
    base,
    form,
    editable,
}: Props & { base: string; form: ProductFormHandle; editable: boolean }) {
    const confirm = useConfirm();
    const categoryOptions = categories.map((category) => ({ value: Number(category.value), label: category.label }));
    const unitsInCategory = units.filter((unit) => unit.unitCategoryId === form.data.unit_category_id);
    const stockUnit = units.find((unit) => unit.id === form.data.stock_unit_id);
    // The shared price as this page loaded it. Sent back with the form, so a price left as it was
    // keeps what's stored even when another company changed it since.
    const [loadedPrice, setLoadedPrice] = useState(product?.salePrice ?? '');
    // The server's rule: a price equal to the loaded one keeps its currency; a changed one is
    // saved in this company's.
    const priceCurrency =
        product?.priceCurrency && sameAmount(form.data.sale_price, loadedPrice)
            ? product.priceCurrency
            : company.currency;

    const submit = async (event: React.FormEvent) => {
        event.preventDefault();
        if (!product) {
            // What was saved is the new starting point, so leaving afterwards doesn't warn.
            form.post(base, { onSuccess: () => form.setDefaults() });
            return;
        }
        if (product.usedBy.length > 0) {
            const confirmed = await confirm({
                title: `Change ${product.name} for every company?`,
                description: usedByText(product.usedBy),
                confirmLabel: 'Save for every company',
            });
            if (!confirmed) return;
        }
        const sentPrice = form.data.sale_price;
        form.transform((data) => ({ ...data, sale_price_loaded: loadedPrice }));
        form.put(`${base}/${product.id}`, {
            preserveScroll: true,
            onSuccess: () => {
                setLoadedPrice(sentPrice);
                form.setDefaults();
            },
        });
    };

    const changeUnitCategory = (id: number) => {
        const reference = referenceUnit(units, id);
        form.setData((data) => ({
            ...data,
            unit_category_id: id,
            stock_unit_id: reference,
            purchase_unit_id: reference,
        }));
    };

    return (
        <Card>
            <CardHeader>
                <CardTitle>Product (all companies)</CardTitle>
                <CardDescription>
                    {editable
                        ? 'Every company shares these details. A change here shows in all of them.'
                        : 'Every company shares these details. You can view them, but not change them.'}
                </CardDescription>
            </CardHeader>
            <form id={PRODUCT_FORM} onSubmit={submit}>
                <fieldset disabled={!editable} className="contents">
                    <CardContent className="grid gap-4 md:grid-cols-2">
                        <Field data-invalid={!!form.errors.name} className="md:col-span-2">
                            <FieldLabel htmlFor="name">Name</FieldLabel>
                            <Input
                                id="name"
                                value={form.data.name}
                                onChange={(event) => form.setData('name', event.target.value)}
                                aria-invalid={!!form.errors.name || undefined}
                                maxLength={255}
                                required
                            />
                            <FieldError>{form.errors.name}</FieldError>
                        </Field>
                        <Field data-invalid={!!form.errors.sku}>
                            <FieldLabel htmlFor="sku">SKU</FieldLabel>
                            <Input
                                id="sku"
                                value={form.data.sku}
                                onChange={(event) => form.setData('sku', event.target.value)}
                                aria-invalid={!!form.errors.sku || undefined}
                                maxLength={64}
                                className="font-mono"
                                required
                            />
                            <FieldError>{form.errors.sku}</FieldError>
                        </Field>
                        <Field data-invalid={!!form.errors.barcode}>
                            <FieldLabel htmlFor="barcode">Barcode</FieldLabel>
                            <Input
                                id="barcode"
                                value={form.data.barcode}
                                onChange={(event) => form.setData('barcode', event.target.value)}
                                aria-invalid={!!form.errors.barcode || undefined}
                                maxLength={64}
                                className="font-mono"
                            />
                            <FieldDescription>Optional. Letters and digits only.</FieldDescription>
                            <FieldError>{form.errors.barcode}</FieldError>
                        </Field>
                        <Field data-invalid={!!form.errors.category_id}>
                            <FieldLabel htmlFor="category_id">Category</FieldLabel>
                            <RecordPicker
                                id="category_id"
                                options={categoryOptions}
                                value={form.data.category_id}
                                onChange={(value) => form.setData('category_id', value)}
                                placeholder="No category"
                                emptyText="No category matches."
                                invalid={!!form.errors.category_id}
                                disabled={!editable}
                            />
                            <FieldError>{form.errors.category_id}</FieldError>
                        </Field>
                        <Field data-invalid={!!form.errors.product_type}>
                            <FieldLabel htmlFor="product_type">Type</FieldLabel>
                            <NativeSelect
                                id="product_type"
                                value={form.data.product_type}
                                onChange={(event) => form.setData('product_type', event.target.value as ProductType)}
                            >
                                <NativeSelectOption value="stocked">Stocked (has stock and moves)</NativeSelectOption>
                                <NativeSelectOption value="service">
                                    Service (delivery, labour; no stock)
                                </NativeSelectOption>
                            </NativeSelect>
                            <FieldError>{form.errors.product_type}</FieldError>
                        </Field>
                        <Field data-invalid={!!form.errors.unit_category_id}>
                            <FieldLabel htmlFor="unit_category_id">Measured in</FieldLabel>
                            <NativeSelect
                                id="unit_category_id"
                                value={form.data.unit_category_id}
                                onChange={(event) => changeUnitCategory(Number(event.target.value))}
                                disabled={!!product || !editable}
                            >
                                {unitCategories(units).map((category) => (
                                    <NativeSelectOption key={category.id} value={category.id}>
                                        {category.name}
                                    </NativeSelectOption>
                                ))}
                            </NativeSelect>
                            {product && <FieldDescription>Fixed once the product exists.</FieldDescription>}
                            <FieldError>{form.errors.unit_category_id}</FieldError>
                        </Field>
                        <Field data-invalid={!!form.errors.stock_unit_id}>
                            <FieldLabel htmlFor="stock_unit_id">Stock unit</FieldLabel>
                            <NativeSelect
                                id="stock_unit_id"
                                value={form.data.stock_unit_id}
                                onChange={(event) => form.setData('stock_unit_id', Number(event.target.value))}
                            >
                                {unitsInCategory.map((unit) => (
                                    <NativeSelectOption key={unit.id} value={unit.id}>
                                        {unitLabel(unit)}
                                    </NativeSelectOption>
                                ))}
                            </NativeSelect>
                            <FieldDescription>
                                Stock, costs, prices and reorder levels are counted in it.
                            </FieldDescription>
                            <FieldError>{form.errors.stock_unit_id}</FieldError>
                        </Field>
                        <Field data-invalid={!!form.errors.purchase_unit_id}>
                            <FieldLabel htmlFor="purchase_unit_id">Purchase unit</FieldLabel>
                            <NativeSelect
                                id="purchase_unit_id"
                                value={form.data.purchase_unit_id}
                                onChange={(event) => form.setData('purchase_unit_id', Number(event.target.value))}
                            >
                                {unitsInCategory.map((unit) => (
                                    <NativeSelectOption key={unit.id} value={unit.id}>
                                        {unitLabel(unit)}
                                    </NativeSelectOption>
                                ))}
                            </NativeSelect>
                            <FieldDescription>The default for purchase orders.</FieldDescription>
                            <FieldError>{form.errors.purchase_unit_id}</FieldError>
                        </Field>
                        <Field data-invalid={!!form.errors.description} className="md:col-span-2">
                            <FieldLabel htmlFor="description">Description</FieldLabel>
                            <Textarea
                                id="description"
                                value={form.data.description}
                                onChange={(event) => form.setData('description', event.target.value)}
                                aria-invalid={!!form.errors.description || undefined}
                                maxLength={5000}
                                rows={3}
                            />
                            <FieldError>{form.errors.description}</FieldError>
                        </Field>
                        <Field data-invalid={!!form.errors.sale_price}>
                            <FieldLabel htmlFor="shared_sale_price">Sale price (all companies)</FieldLabel>
                            <MoneyInput
                                id="shared_sale_price"
                                scale={4}
                                currency={priceCurrency}
                                value={form.data.sale_price}
                                onChange={(value) => form.setData('sale_price', value)}
                                aria-invalid={!!form.errors.sale_price || undefined}
                                placeholder="No price"
                            />
                            <FieldDescription>
                                {stockUnit ? `Per ${stockUnit.name}, in ${priceCurrency}. ` : `In ${priceCurrency}. `}
                                Used by companies with this currency that set no price of their own.
                            </FieldDescription>
                            <FieldError>{form.errors.sale_price}</FieldError>
                        </Field>
                        {product && can.changeOwner && <OwnerField product={product} form={form} />}
                    </CardContent>
                </fieldset>
                {editable && (
                    <CardFooter className="justify-end">
                        <Button type="submit" disabled={form.processing || (!!product && !form.isDirty)}>
                            {product ? 'Save product' : 'Create product'}
                        </Button>
                    </CardFooter>
                )}
            </form>
        </Card>
    );
}

function OwnerField({ product, form }: { product: ProductDetail; form: ProductFormHandle }) {
    const { companies } = usePage<SharedProps>().props;
    // The owner may be a company that's no longer active, which the shared list leaves out.
    const options = companies.some((company) => company.id === product.ownerCompany.id)
        ? companies
        : [product.ownerCompany, ...companies];

    return (
        <Field data-invalid={!!form.errors.owner_company_id}>
            <FieldLabel htmlFor="owner_company_id">Owned by</FieldLabel>
            <NativeSelect
                id="owner_company_id"
                value={form.data.owner_company_id ?? product.ownerCompany.id}
                onChange={(event) => form.setData('owner_company_id', Number(event.target.value))}
            >
                {options.map((company) => (
                    <NativeSelectOption key={company.id} value={company.id}>
                        {company.name}
                    </NativeSelectOption>
                ))}
            </NativeSelect>
            <FieldDescription>A label only: it grants nothing. Only super admins change it.</FieldDescription>
            <FieldError>{form.errors.owner_company_id}</FieldError>
        </Field>
    );
}

function SettingsCard({
    company,
    product,
    settings,
    units,
    base,
    form,
    editable,
}: Props & { product: ProductDetail; base: string; form: SettingsFormHandle; editable: boolean }) {
    const stockUnit = units.find((unit) => unit.id === product.stockUnitId);
    const defaultPurchaseUnit = units.find((unit) => unit.id === product.purchaseUnitId);
    const unitsInCategory = units.filter((unit) => unit.unitCategoryId === stockUnit?.unitCategoryId);
    const perUnit = stockUnit ? `Per ${stockUnit.name}.` : undefined;
    const isService = product.type === 'service';
    // Only people who may edit this company's settings get the average cost.
    const showCost = settings?.averageCost !== undefined;
    const sharedPrice = sharedPriceHere(product, company);
    const salePriceHint =
        sharedPrice !== null
            ? `Leave empty to use the shared price (${formatMoney(sharedPrice, company.currency, 4)}).`
            : product.salePrice !== null && product.priceCurrency
              ? `The shared price is in ${product.priceCurrency}, so ${company.name} has no price unless you set one.`
              : `Leave empty while there's no shared price: ${company.name} then has no price.`;

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        form.put(`${base}/${product.id}/settings`, {
            preserveScroll: true,
            // The product form has a purchase unit too, so these errors come back under their own name.
            errorBag: 'settings',
            onSuccess: () => form.setDefaults(),
        });
    };

    return (
        <Card>
            <CardHeader>
                <CardTitle>{company.name} settings</CardTitle>
                <CardDescription>
                    {editable
                        ? `Only ${company.name} uses these. Other companies set their own.`
                        : `Only ${company.name} uses these. You can view them, but not change them.`}
                </CardDescription>
            </CardHeader>
            <form id={SETTINGS_FORM} onSubmit={submit}>
                <fieldset disabled={!editable} className="contents">
                    <CardContent className="grid gap-4 md:grid-cols-2">
                        <Field data-invalid={!!form.errors.sale_price}>
                            <FieldLabel htmlFor="sale_price">Sale price here</FieldLabel>
                            <MoneyInput
                                id="sale_price"
                                scale={4}
                                currency={company.currency}
                                value={form.data.sale_price}
                                onChange={(value) => form.setData('sale_price', value)}
                                aria-invalid={!!form.errors.sale_price || undefined}
                                placeholder={sharedPrice ?? 'No price'}
                            />
                            <FieldDescription>
                                {perUnit} {salePriceHint}
                            </FieldDescription>
                            <FieldError>{form.errors.sale_price}</FieldError>
                        </Field>
                        {showCost && (
                            <Field data-invalid={!!form.errors.average_cost}>
                                <FieldLabel htmlFor="average_cost">Average cost</FieldLabel>
                                <MoneyInput
                                    id="average_cost"
                                    scale={4}
                                    currency={company.currency}
                                    value={form.data.average_cost}
                                    onChange={(value) => form.setData('average_cost', value)}
                                    aria-invalid={!!form.errors.average_cost || undefined}
                                />
                                <FieldDescription>
                                    {perUnit} The opening cost; stock moves will keep it up to date.
                                </FieldDescription>
                                <FieldError>{form.errors.average_cost}</FieldError>
                            </Field>
                        )}
                        <Field data-invalid={!!form.errors.reorder_level}>
                            <FieldLabel htmlFor="reorder_level">Reorder level</FieldLabel>
                            <QuantityInput
                                id="reorder_level"
                                unit={stockUnit?.name}
                                value={form.data.reorder_level}
                                onChange={(value) => form.setData('reorder_level', value)}
                                aria-invalid={!!form.errors.reorder_level || undefined}
                                disabled={isService && !form.data.reorder_level}
                                placeholder={isService ? 'Services have no stock' : 'None'}
                            />
                            <FieldError>{form.errors.reorder_level}</FieldError>
                        </Field>
                        <Field data-invalid={!!form.errors.purchase_unit_id}>
                            <FieldLabel htmlFor="settings_purchase_unit_id">Purchase unit</FieldLabel>
                            <NativeSelect
                                id="settings_purchase_unit_id"
                                value={form.data.purchase_unit_id ?? ''}
                                onChange={(event) =>
                                    form.setData(
                                        'purchase_unit_id',
                                        event.target.value === '' ? null : Number(event.target.value),
                                    )
                                }
                            >
                                <NativeSelectOption value="">
                                    Same as the product{defaultPurchaseUnit ? ` (${defaultPurchaseUnit.name})` : ''}
                                </NativeSelectOption>
                                {unitsInCategory.map((unit) => (
                                    <NativeSelectOption key={unit.id} value={unit.id}>
                                        {unitLabel(unit)}
                                    </NativeSelectOption>
                                ))}
                            </NativeSelect>
                            <FieldError>{form.errors.purchase_unit_id}</FieldError>
                        </Field>
                    </CardContent>
                </fieldset>
                {editable && (
                    <CardFooter className="justify-end">
                        <Button type="submit" disabled={form.processing || !form.isDirty}>
                            Save {company.name} settings
                        </Button>
                    </CardFooter>
                )}
            </form>
        </Card>
    );
}

function ProductStatus({
    product,
    settings,
    company,
}: {
    product: ProductDetail;
    settings: CompanySettings | null;
    company: Company;
}) {
    return (
        <span className="flex flex-wrap items-center gap-2">
            <span className="font-mono">{product.sku}</span>
            <span className="text-muted-foreground">Owned by {product.ownerCompany.name}</span>
            {!product.active && <Badge variant="outline">Archived in every company</Badge>}
            {settings && !settings.active && <Badge variant="outline">Hidden in {company.name}</Badge>}
        </span>
    );
}

function ArchiveToggle({ url, product }: { url: string; product: ProductDetail }) {
    const confirm = useConfirm();

    const toggle = async () => {
        const usedBy = product.usedBy.length > 0 ? `${usedByText(product.usedBy)} ` : '';
        const confirmed = await confirm(
            product.active
                ? {
                      title: `Archive ${product.name}?`,
                      description: `${usedBy}It leaves the product lists of every company. It still opens and keeps its history, and you can restore it.`,
                      confirmLabel: 'Archive',
                      destructive: true,
                  }
                : {
                      title: `Restore ${product.name}?`,
                      description: 'It comes back in the product lists of every company that hasn’t hidden it.',
                      confirmLabel: 'Restore',
                  },
        );
        if (!confirmed) return;
        const options = { preserveScroll: true, onError: showError };
        if (product.active) {
            router.post(url, {}, options);
        } else {
            router.delete(url, options);
        }
    };

    return (
        <Button type="button" variant="outline" onClick={toggle}>
            {product.active ? 'Archive' : 'Restore'}
        </Button>
    );
}

function HideToggle({
    url,
    product,
    settings,
    company,
}: {
    url: string;
    product: ProductDetail;
    settings: CompanySettings;
    company: Company;
}) {
    const confirm = useConfirm();

    const toggle = async () => {
        const confirmed = await confirm(
            settings.active
                ? {
                      title: `Hide ${product.name} in ${company.name}?`,
                      description:
                          'It leaves this company’s product lists only. Other companies still see it, and it still opens here.',
                      confirmLabel: 'Hide here',
                  }
                : {
                      title: `Show ${product.name} in ${company.name} again?`,
                      description: 'It comes back in this company’s product lists.',
                      confirmLabel: 'Show here',
                  },
        );
        if (!confirmed) return;
        const options = { preserveScroll: true, onError: showError };
        if (settings.active) {
            router.post(url, {}, options);
        } else {
            router.delete(url, options);
        }
    };

    return (
        <Button type="button" variant="outline" onClick={toggle}>
            {settings.active ? 'Hide here' : 'Show here'}
        </Button>
    );
}
