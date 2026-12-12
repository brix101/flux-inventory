import { Link, router, useForm, usePage, usePoll } from '@inertiajs/react';
import {
    ArchiveIcon,
    ArchiveRestoreIcon,
    ArrowRightLeftIcon,
    BoxesIcon,
    CopyIcon,
    EyeIcon,
    EyeOffIcon,
    GlobeIcon,
    ImagePlusIcon,
    LockIcon,
    PencilIcon,
    ShoppingCartIcon,
    Trash2Icon,
    UserCheckIcon,
} from 'lucide-react';
import { useRef, useState } from 'react';

import { useConfirm, type Confirm } from '@/components/confirm-dialog';
import { MoneyInput } from '@/components/fields/money-input';
import { QuantityInput } from '@/components/fields/quantity-input';
import { RecordPicker } from '@/components/fields/record-picker';
import { HistoryPanel } from '@/components/history-panel';
import { SupplierPricesTab } from '@/components/products/supplier-prices-tab';
import { ProductImage } from '@/components/product-image';
import { AskToCheckDialog } from '@/components/record/ask-to-check-dialog';
import { RecordHeader } from '@/components/record/record-header';
import { RecordMenu, confirmThenToggle, type RecordMenuItem } from '@/components/record/record-menu';
import { RecordPager, useBackToList } from '@/components/record/record-pager';
import { RECORD_CARD, RECORD_CARD_HEADER, RecordPage } from '@/components/record/record-page';
import { RecordTabs, useRecordTabs } from '@/components/record/record-tabs';
import { EnterSubmits, SaveActions, UnsavedBadge } from '@/components/record/save-actions';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { Card, CardContent, CardDescription, CardHeader } from '@/components/ui/card';
import { Field, FieldDescription, FieldError, FieldLabel, FieldLegend, FieldSet } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { Spinner } from '@/components/ui/spinner';
import { Textarea } from '@/components/ui/textarea';
import { useCan } from '@/hooks/use-can';
import { useRecordSave } from '@/hooks/use-record-save';
import { useSaveShortcut } from '@/hooks/use-save-shortcut';
import { AppLayout } from '@/layouts/app-layout';
import { formatMoney, sameAmount } from '@/lib/money';
import { companySettingsText, joinNames, sharedDetailsText } from '@/lib/product-cards';
import { formatQuantity } from '@/lib/quantity';
import { submitPart, type SaveResult } from '@/lib/record-save';
import { changedAmong, fieldsExcept, hasFieldErrors } from '@/lib/record-tabs';
import type { Company, HistoryEntry, SharedProps } from '@/types';
import type {
    CategoryOption,
    CompanySettings,
    Margin,
    ProductAbilities,
    ProductCopy,
    ProductDetail,
    ProductType,
    StockSummary,
    UnitOption,
} from '@/types/catalog';
import type { Note } from '@/types/notes';
import type { SupplierPriceRow } from '@/types/purchasing';

interface Props {
    company: Company;
    product: ProductDetail | null;
    settings: CompanySettings | null;
    /** On the new-product page opened by Duplicate (`?from=`): what it starts from. */
    copy?: ProductCopy | null;
    units: UnitOption[];
    categories: CategoryOption[];
    can: ProductAbilities;
    history?: HistoryEntry[];
    /** This company's notes on the product (deferred with the history). */
    notes?: Note[];
    /** Left out on a Service and without the stock lists' permissions. */
    stock?: StockSummary;
    /** Left out without `products:edit`; `null` when there's no price here or no cost. */
    margin?: Margin | null;
    /** The Purchase tab's rows (deferred); left out without `suppliers:view`. */
    supplierPrices?: SupplierPriceRow[];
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

/** The shared fields on top of the page, above the tabs; the rest are in General information. */
const SHEET_FIELDS = ['sku', 'name', 'barcode'] as const;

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

function ViewOnlyBadge() {
    return (
        <Badge variant="outline">
            <LockIcon data-icon="inline-start" />
            View only
        </Badge>
    );
}

/** "Beta Supply also uses this product.", for the confirm before a change every company sees. */
function usedByText(usedBy: ProductDetail['usedBy']) {
    return `${joinNames(usedBy.map((company) => company.name))} also ${usedBy.length > 1 ? 'use' : 'uses'} this product.`;
}

/** The shared price as this company reads it: the price used here only when the currency matches. */
function sharedPriceHere(product: ProductDetail, company: Company) {
    return product.salePrice !== null && product.priceCurrency === company.currency ? product.salePrice : null;
}

export default function ProductForm(props: Props) {
    const { company, product } = props;
    const base = `/${company.code}/products`;
    const title = product ? product.name : 'New product';
    const backToList = useBackToList(base);
    // The new-product page's query is Duplicate's `?from=`, not a list's: it goes back to the plain list.
    const listHref = product ? backToList : base;

    return (
        <AppLayout title={title} breadcrumbs={[{ label: title }]} listHref={listHref}>
            {/* A new form state per product: after creating, the page opens on the saved product. */}
            <ProductRecord key={product?.id ?? 'new'} {...props} base={base} title={title} />
        </AppLayout>
    );
}

function ProductRecord(props: Props & { base: string; title: string }) {
    const { company, product, settings, can, base, title } = props;
    const confirm = useConfirm();
    const allows = useCan();
    const [asking, setAsking] = useState(false);
    const productForm = useProductForm(props);
    const settingsForm = useSettingsForm(settings);
    // The shared price as this page loaded it. Sent back with the form, so a price left as it was
    // keeps what's stored even when another company changed it since.
    const [loadedPrice, setLoadedPrice] = useState(product?.salePrice ?? '');
    // The cost as this page loaded it, sent back with the settings: a cost left as it was keeps
    // what's stored, even when a receipt changed it since.
    const [loadedCost, setLoadedCost] = useState(settings?.averageCost ?? '');
    // The shared details as last loaded or saved (the form's defaults): the General information
    // tab's unsaved marker compares with them.
    const [savedProduct, setSavedProduct] = useState(productForm.data);

    const saveProduct = async (): Promise<SaveResult> => {
        if (!product) {
            // A new product gets the next automatic SKU when saved, so none is sent.
            productForm.transform(({ sku: _sku, ...data }) => data);
            // What was saved is the new starting point, so leaving afterwards doesn't warn.
            return submitPart(
                (options) => productForm.post(base, options),
                {
                    onSuccess: () => productForm.setDefaults(),
                },
                productForm,
            );
        }
        if (product.usedBy.length > 0) {
            const confirmed = await confirm({
                title: `Change ${product.name} for every company?`,
                description: usedByText(product.usedBy),
                confirmLabel: 'Save for every company',
            });
            if (!confirmed) return 'cancelled';
        }
        // What was sent becomes the starting point; anything typed while it saves stays unsaved.
        let sent = productForm.data;
        // The SKU is read-only: it's never sent.
        productForm.transform((data) => {
            sent = data;
            const { sku: _sku, ...changes } = data;
            return { ...changes, sale_price_loaded: loadedPrice };
        });
        return submitPart(
            (options) => productForm.put(`${base}/${product.id}`, options),
            {
                preserveScroll: true,
                onSuccess: () => {
                    setLoadedPrice(sent.sale_price);
                    setSavedProduct(sent);
                    productForm.setDefaults(sent);
                },
            },
            productForm,
        );
    };

    const saveSettings = (): Promise<SaveResult> => {
        if (!product) return Promise.resolve('cancelled');
        let sent = settingsForm.data;
        settingsForm.transform((data) => {
            sent = data;
            return { ...data, average_cost_loaded: loadedCost };
        });
        return submitPart(
            (options) => settingsForm.put(`${base}/${product.id}/settings`, options),
            {
                preserveScroll: true,
                // The product form has a purchase unit too, so these errors come back under their own name.
                errorBag: 'settings',
                onSuccess: () => {
                    setLoadedCost(sent.average_cost);
                    settingsForm.setDefaults(sent);
                },
            },
            settingsForm,
        );
    };

    const productEditable = product ? can.editCatalog : can.create;
    const settingsEditable = !!product && !!settings && can.editSettings;
    const record = useRecordSave(
        [
            { form: productForm, editable: productEditable, always: !product, save: saveProduct },
            { form: settingsForm, editable: settingsEditable, save: saveSettings },
        ],
        // After a Save that came back with errors (the header's or the leave dialog's), the first part with them opens.
        { afterSave: () => tabs.saved() },
    );
    const showsSettings = !!product && !!settings;
    // The rows are deferred: the permission tells whether they're coming.
    const showsPurchase = !!product && allows('suppliers:view');
    // The SKU, name and barcode sit above the tabs: their errors open no tab.
    const generalFields = fieldsExcept(productForm.data, SHEET_FIELDS);
    const generalInvalid = hasFieldErrors(productForm.errors, generalFields);
    const settingsInvalid = hasFieldErrors(settingsForm.errors, Object.keys(settingsForm.data));
    const tabs = useRecordTabs([
        { value: 'general', invalid: generalInvalid },
        ...(showsSettings ? [{ value: 'settings', invalid: settingsInvalid }] : []),
        ...(showsPurchase ? [{ value: 'purchase', invalid: false }] : []),
    ]);
    const save = () => void record.save();
    useSaveShortcut(save, record.dirty && !record.running);

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        save();
    };

    return (
        <RecordPage
            header={
                <RecordHeader
                    title={title}
                    description={product && <ProductStatus product={product} settings={settings} company={company} />}
                    actions={
                        <>
                            {(productEditable || settingsEditable) && (
                                <SaveActions
                                    isNew={!product}
                                    dirty={record.dirty}
                                    running={record.running}
                                    onSave={save}
                                    onDiscard={record.discard}
                                />
                            )}
                            {product && (
                                <RecordMenu
                                    disabled={record.running}
                                    items={[
                                        {
                                            key: 'ask-to-check',
                                            label: 'Ask to check',
                                            icon: UserCheckIcon,
                                            onSelect: () => setAsking(true),
                                        },
                                        can.create && {
                                            key: 'duplicate',
                                            label: 'Duplicate',
                                            icon: CopyIcon,
                                            href: `${base}/create?from=${product.id}`,
                                        },
                                        can.hide &&
                                            settings &&
                                            hideItem(confirm, `${base}/${product.id}/company-archive`, {
                                                product,
                                                settings,
                                                company,
                                            }),
                                        can.editCatalog &&
                                            archiveItem(confirm, `${base}/${product.id}/archive`, product),
                                    ]}
                                />
                            )}
                            {product && (
                                <AskToCheckDialog
                                    type="product"
                                    id={product.id}
                                    label={product.name}
                                    noun="product"
                                    open={asking}
                                    onOpenChange={setAsking}
                                />
                            )}
                        </>
                    }
                    pager={product && <RecordPager path={base} />}
                />
            }
            aside={
                product && (
                    <HistoryPanel
                        history={props.history}
                        notes={props.notes}
                        notesOn={{ type: 'product', id: product.id }}
                        timeZone={company.timezone}
                        saving={record.running}
                    />
                )
            }
        >
            {product && props.stock && (
                <SummaryButtons base={`/${company.code}`} product={product} stock={props.stock} />
            )}
            <Card className={RECORD_CARD}>
                <ProductSheet
                    {...props}
                    form={productForm}
                    editable={productEditable}
                    locked={record.running}
                    onSubmit={submit}
                />
                <CardContent className="border-t pt-(--card-spacing)">
                    <RecordTabs
                        value={tabs.value}
                        onValueChange={tabs.onValueChange}
                        tabs={[
                            {
                                value: 'general',
                                label: 'General information',
                                dirty: changedAmong(productForm.data, savedProduct, generalFields),
                                invalid: generalInvalid,
                                content: (
                                    <ProductGeneral
                                        {...props}
                                        form={productForm}
                                        editable={productEditable}
                                        loadedPrice={loadedPrice}
                                        locked={record.running}
                                        onSubmit={submit}
                                    />
                                ),
                            },
                            ...(product && settings
                                ? [
                                      {
                                          value: 'settings',
                                          label: `${company.name} settings`,
                                          dirty: settingsForm.isDirty,
                                          invalid: settingsInvalid,
                                          content: (
                                              <SettingsPanel
                                                  {...props}
                                                  product={product}
                                                  form={settingsForm}
                                                  editable={settingsEditable}
                                                  locked={record.running}
                                                  onSubmit={submit}
                                              />
                                          ),
                                      },
                                  ]
                                : []),
                            ...(product && showsPurchase
                                ? [
                                      {
                                          value: 'purchase',
                                          label: 'Purchase',
                                          dirty: false,
                                          invalid: false,
                                          content: (
                                              <SupplierPricesTab
                                                  company={company}
                                                  product={product}
                                                  units={props.units}
                                                  prices={props.supplierPrices}
                                                  editable={allows('suppliers:edit')}
                                                  changeOwner={can.changeOwner}
                                                  locked={record.running}
                                              />
                                          ),
                                      },
                                  ]
                                : []),
                        ]}
                    />
                </CardContent>
            </Card>
        </RecordPage>
    );
}

/**
 * Odoo-style counts above the form, each opening its list filtered to the product. Later sprints
 * add Sold (18) and Used in (26) to this row.
 */
function SummaryButtons({ base, product, stock }: { base: string; product: ProductDetail; stock: StockSummary }) {
    const buttons = [
        stock.onHand !== undefined && {
            key: 'on-hand',
            href: `${base}/stock?product=${product.id}`,
            icon: BoxesIcon,
            value: stock.onHand,
            label: 'On hand',
        },
        stock.forecast !== undefined && {
            key: 'forecast',
            href: `${base}/stock/moves?product=${product.id}`,
            icon: ArrowRightLeftIcon,
            value: stock.forecast,
            label: 'Forecast',
        },
        stock.purchased !== undefined && {
            key: 'purchased',
            href: `${base}/purchase-orders?product=${product.id}`,
            icon: ShoppingCartIcon,
            value: stock.purchased,
            label: 'Purchased',
        },
    ].filter((button) => button !== false);

    return (
        <nav aria-label="Product summary" className="ml-auto flex flex-wrap justify-end gap-2">
            {buttons.map(({ key, href, icon: Icon, value, label }) => {
                const amount = `${formatQuantity(value)} ${stock.unit}`;
                return (
                    <Button
                        key={key}
                        variant="outline"
                        className="gap-2 px-2.5"
                        render={<Link href={href} />}
                        nativeButton={false}
                        aria-label={`${amount} ${label.toLowerCase()}`}
                    >
                        <Icon className="size-4 text-muted-foreground" aria-hidden="true" />
                        <span className="font-medium tabular-nums">{amount}</span>
                        <span className="text-xs text-muted-foreground">{label}</span>
                    </Button>
                );
            })}
        </nav>
    );
}

function useProductForm({ product, copy, units }: Props) {
    // A product's own values, else Duplicate's copy on a new product, else a blank form.
    const from = product ?? copy ?? null;
    const unitCategoryId =
        copy?.unitCategoryId ??
        units.find((unit) => unit.id === product?.stockUnitId)?.unitCategoryId ??
        units[0]?.unitCategoryId ??
        0;
    const reference = referenceUnit(units, unitCategoryId);

    return useForm<ProductData>({
        name: from?.name ?? '',
        sku: product?.sku ?? '',
        barcode: product?.barcode ?? '',
        category_id: from?.categoryId ?? null,
        product_type: from?.type ?? 'stocked',
        unit_category_id: unitCategoryId,
        stock_unit_id: from?.stockUnitId ?? reference,
        purchase_unit_id: from?.purchaseUnitId ?? reference,
        description: from?.description ?? '',
        sale_price: from?.salePrice ?? '',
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

function ProductSheet({
    product,
    can,
    base,
    form,
    editable,
    locked,
    onSubmit,
}: Props & {
    base: string;
    form: ProductFormHandle;
    editable: boolean;
    /** Off while the page saves, so nothing typed meanwhile is lost or marked saved. */
    locked: boolean;
    onSubmit: (event: React.FormEvent) => void;
}) {
    return (
        <>
            <CardHeader className={RECORD_CARD_HEADER}>
                <div className="flex flex-wrap items-center gap-2">
                    <Badge variant="outline">
                        <GlobeIcon data-icon="inline-start" />
                        Shared
                    </Badge>
                    {!editable && <ViewOnlyBadge />}
                    <UnsavedBadge show={form.isDirty} />
                </div>
                <CardDescription>
                    {product ? sharedDetailsText(product.usedBy) : 'Every company shares these details.'}
                </CardDescription>
            </CardHeader>
            <form onSubmit={onSubmit}>
                <CardContent>
                    {/* Name and codes on the left, the picture top right; on narrow screens the picture comes first. */}
                    <div className="flex flex-col-reverse gap-4 sm:flex-row sm:items-start">
                        {/* Only the fields lock: the picture still opens for readers and while saving. */}
                        <fieldset disabled={!editable || locked} className="contents">
                            <div className="grid min-w-0 flex-1 gap-4 sm:grid-cols-2">
                                <div className="flex flex-col gap-2 sm:col-span-2">
                                    <SkuLine sku={product?.sku} error={form.errors.sku} />
                                    <Field data-invalid={!!form.errors.name}>
                                        <FieldLabel htmlFor="name">Name</FieldLabel>
                                        <Input
                                            id="name"
                                            value={form.data.name}
                                            onChange={(event) => form.setData('name', event.target.value)}
                                            aria-invalid={!!form.errors.name || undefined}
                                            maxLength={255}
                                            className="h-10 text-lg font-medium md:text-lg"
                                            required
                                        />
                                        <FieldError>{form.errors.name}</FieldError>
                                    </Field>
                                </div>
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
                                    <FieldDescription>Optional; letters and digits.</FieldDescription>
                                    <FieldError>{form.errors.barcode}</FieldError>
                                </Field>
                            </div>
                            <EnterSubmits />
                        </fieldset>
                        {product ? (
                            <ProductImageField
                                product={product}
                                url={`${base}/${product.id}/image`}
                                editable={can.editCatalog}
                                locked={locked}
                            />
                        ) : (
                            <div className="flex w-32 shrink-0 flex-col gap-1.5">
                                <ProductImage src={null} alt="" className="size-32" />
                                <p className="text-xs text-muted-foreground">Save to add an image.</p>
                            </div>
                        )}
                    </div>
                </CardContent>
            </form>
        </>
    );
}

function ProductGeneral({
    company,
    product,
    units,
    categories,
    can,
    form,
    editable,
    locked,
    loadedPrice,
    onSubmit,
}: Props & {
    form: ProductFormHandle;
    editable: boolean;
    /** Off while the page saves, so nothing typed meanwhile is lost or marked saved. */
    locked: boolean;
    loadedPrice: string;
    onSubmit: (event: React.FormEvent) => void;
}) {
    const categoryOptions = categories.map((category) => ({ value: Number(category.value), label: category.label }));
    const unitsInCategory = units.filter((unit) => unit.unitCategoryId === form.data.unit_category_id);
    const stockUnit = units.find((unit) => unit.id === form.data.stock_unit_id);
    // The server's rule: a price equal to the loaded one keeps its currency; a changed one is
    // saved in this company's.
    const priceCurrency =
        product?.priceCurrency && sameAmount(form.data.sale_price, loadedPrice)
            ? product.priceCurrency
            : company.currency;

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
        <form onSubmit={onSubmit}>
            <fieldset disabled={!editable || locked} className="contents">
                <div className="flex flex-col gap-6">
                    <div className="grid gap-6 md:grid-cols-2">
                        <FieldSet className="min-w-0">
                            <FieldLegend variant="label" className="mb-3 text-muted-foreground">
                                General
                            </FieldLegend>
                            <Field data-invalid={!!form.errors.product_type}>
                                <FieldLabel htmlFor="product_type">Type</FieldLabel>
                                <NativeSelect
                                    id="product_type"
                                    value={form.data.product_type}
                                    onChange={(event) =>
                                        form.setData('product_type', event.target.value as ProductType)
                                    }
                                >
                                    <NativeSelectOption value="stocked">
                                        Stocked (has stock and moves)
                                    </NativeSelectOption>
                                    <NativeSelectOption value="service">
                                        Service (delivery, labour; no stock)
                                    </NativeSelectOption>
                                </NativeSelect>
                                <FieldError>{form.errors.product_type}</FieldError>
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
                                    disabled={!editable || locked}
                                />
                                <FieldError>{form.errors.category_id}</FieldError>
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
                                    {stockUnit
                                        ? `Per ${stockUnit.name}, in ${priceCurrency}. `
                                        : `In ${priceCurrency}. `}
                                    Used by companies with this currency that set no price of their own.
                                </FieldDescription>
                                <FieldError>{form.errors.sale_price}</FieldError>
                            </Field>
                            {product && can.changeOwner && <OwnerField product={product} form={form} />}
                        </FieldSet>
                        <FieldSet className="min-w-0">
                            <FieldLegend variant="label" className="mb-3 text-muted-foreground">
                                Units
                            </FieldLegend>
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
                        </FieldSet>
                    </div>
                    <Field data-invalid={!!form.errors.description}>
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
                </div>
                <EnterSubmits />
            </fieldset>
        </form>
    );
}

/**
 * The SKU above the name, read-only: a new product (or Duplicate) shows none, gets the next one of
 * the company's series when saved, and it never changes afterwards. On create the only thing shown
 * here is the rare "P2600004 was just taken by another product. Save again."
 */
function SkuLine({ sku, error }: { sku: string | undefined; error: string | undefined }) {
    if (sku === undefined) {
        return error ? <FieldError>{error}</FieldError> : null;
    }
    return (
        <p
            className="flex min-h-7 items-center font-mono text-sm text-muted-foreground"
            title="SKU"
            aria-label={`SKU ${sku}`}
        >
            {sku}
        </p>
    );
}

/** The image types the server takes (it checks the content too). */
const IMAGE_TYPES = 'image/jpeg,image/png,image/webp';
const MAX_IMAGE_BYTES = 5 * 1024 * 1024;

/**
 * The product's picture, shared by every company, top right of the product card. Editors get
 * replace and remove buttons over it (shown on hover or keyboard focus, always on touch screens).
 * Uploads are optimized in the background: until that's done the box shows the previous picture
 * with "Processing image…" and the page polls for the result. Clicking the picture opens it at
 * full size (512 px), with the same replace and remove actions for editors; there's no zoom while
 * an upload is running or processing, since the new picture isn't there yet.
 */
function ProductImageField({
    product,
    url,
    editable,
    locked,
}: {
    product: ProductDetail;
    url: string;
    editable: boolean;
    /** The page is saving: no uploads or removals meanwhile; viewing still works. */
    locked: boolean;
}) {
    const confirm = useConfirm();
    const input = useRef<HTMLInputElement>(null);
    const [running, setRunning] = useState<'upload' | 'remove' | null>(null);
    const [error, setError] = useState<string | null>(null);
    const [zoomed, setZoomed] = useState(false);
    const hasImage = product.imageUrl !== null || product.imagePending;
    const busy = running !== null || locked;

    const visitOptions = (action: 'upload' | 'remove') => ({
        preserveScroll: true,
        onStart: () => {
            setRunning(action);
            setError(null);
        },
        onFinish: () => setRunning(null),
        onError: (errors: Record<string, string>) => setError(errors.image ?? Object.values(errors)[0] ?? null),
    });

    const upload = (event: React.ChangeEvent<HTMLInputElement>) => {
        const image = event.target.files?.[0];
        // Cleared so choosing the same file again (after fixing it) still uploads.
        event.target.value = '';
        if (!image) return;
        // The server checks this too; refusing here saves sending a large file only to be refused
        // (or cut off by the upload limit, which would come back as an error page, not a message).
        if (image.size > MAX_IMAGE_BYTES) {
            setError('The image must be 5 MB or smaller.');
            return;
        }
        setZoomed(false);
        router.post(url, { image }, { ...visitOptions('upload'), forceFormData: true });
    };

    const remove = async () => {
        const confirmed = await confirm({
            title: `Remove the image of ${product.name}?`,
            description: 'Every company stops seeing it. You can upload another one later.',
            confirmLabel: 'Remove image',
            destructive: true,
        });
        if (!confirmed) return;
        setZoomed(false);
        router.delete(url, visitOptions('remove'));
    };

    const chooseFile = () => input.current?.click();
    const status = running === 'upload' ? 'Uploading…' : product.imagePending ? 'Processing image…' : null;
    const canZoom = product.imageUrl !== null && !status;

    return (
        <div className="flex w-32 shrink-0 flex-col gap-1.5">
            <div className="group/image relative size-32">
                {/* The zoom button and the hover buttons are siblings: buttons can't nest. */}
                {canZoom ? (
                    <button
                        type="button"
                        onClick={() => setZoomed(true)}
                        aria-label="View image"
                        className="block size-32 cursor-zoom-in rounded-md outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
                    >
                        <ProductImage src={product.imageUrl} alt={product.name} className="size-32" />
                    </button>
                ) : (
                    <ProductImage src={product.imageUrl} alt={product.name} className="size-32" />
                )}
                {editable && !hasImage && (
                    <button
                        type="button"
                        onClick={chooseFile}
                        disabled={busy}
                        aria-label="Upload image"
                        className="absolute inset-0 flex items-end justify-center rounded-md pb-2 text-xs text-muted-foreground outline-none hover:bg-muted/60 hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/50 disabled:pointer-events-none"
                    >
                        <span className="flex items-center gap-1">
                            <ImagePlusIcon className="size-3.5" aria-hidden="true" />
                            Upload
                        </span>
                    </button>
                )}
                {status && (
                    <div
                        className="absolute inset-0 flex flex-col items-center justify-center gap-1.5 rounded-md bg-background/75 px-2 text-center text-xs text-muted-foreground"
                        aria-live="polite"
                    >
                        <Spinner aria-hidden="true" />
                        {status}
                        {product.imagePending && <PollWhilePending />}
                    </div>
                )}
                {editable && hasImage && (
                    <div className="absolute top-1 right-1 flex gap-1 opacity-0 transition-opacity group-hover/image:opacity-100 group-focus-within/image:opacity-100 pointer-coarse:opacity-100">
                        <Button
                            type="button"
                            variant="outline"
                            size="icon-sm"
                            disabled={busy}
                            onClick={chooseFile}
                            aria-label="Replace image"
                            title="Replace image"
                        >
                            <PencilIcon />
                        </Button>
                        <Button
                            type="button"
                            variant="outline"
                            size="icon-sm"
                            disabled={busy}
                            onClick={remove}
                            aria-label="Remove image"
                            title="Remove image"
                        >
                            <Trash2Icon />
                        </Button>
                    </div>
                )}
            </div>
            {editable && (
                <>
                    <input
                        ref={input}
                        id="product_image"
                        type="file"
                        accept={IMAGE_TYPES}
                        className="sr-only"
                        onChange={upload}
                        aria-invalid={!!error || undefined}
                        tabIndex={-1}
                    />
                    {error ? (
                        <FieldError>{error}</FieldError>
                    ) : (
                        <p className="text-xs text-muted-foreground">JPEG, PNG or WebP, up to 5 MB.</p>
                    )}
                </>
            )}
            <Dialog open={zoomed && canZoom} onOpenChange={setZoomed}>
                <DialogContent className="sm:max-w-[calc(512px+2rem)]">
                    <DialogHeader>
                        <DialogTitle className="pr-8">{product.name}</DialogTitle>
                    </DialogHeader>
                    <div className="flex justify-center">
                        {/* Its natural size at most (512 px), smaller only when the screen is. */}
                        <img
                            src={product.imageUrl ?? undefined}
                            alt={product.name}
                            className="max-h-[70vh] max-w-full rounded-md object-contain"
                        />
                    </div>
                    {editable && error && <FieldError>{error}</FieldError>}
                    {editable && (
                        <DialogFooter>
                            <Button type="button" variant="outline" disabled={busy} onClick={remove}>
                                <Trash2Icon aria-hidden="true" />
                                Remove image
                            </Button>
                            <Button type="button" variant="outline" disabled={busy} onClick={chooseFile}>
                                <PencilIcon aria-hidden="true" />
                                Replace image
                            </Button>
                        </DialogFooter>
                    )}
                </DialogContent>
            </Dialog>
        </div>
    );
}

/** Reloads the product every 2 seconds while its image is processing; unmounting stops it. */
function PollWhilePending() {
    usePoll(2000, { only: ['product'] });
    return null;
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

function SettingsPanel({
    company,
    product,
    settings,
    margin,
    units,
    form,
    editable,
    locked,
    onSubmit,
}: Props & {
    product: ProductDetail;
    form: SettingsFormHandle;
    editable: boolean;
    /** Off while the page saves, so nothing typed meanwhile is lost or marked saved. */
    locked: boolean;
    onSubmit: (event: React.FormEvent) => void;
}) {
    const stockUnit = units.find((unit) => unit.id === product.stockUnitId);
    const defaultPurchaseUnit = units.find((unit) => unit.id === product.purchaseUnitId);
    const unitsInCategory = units.filter((unit) => unit.unitCategoryId === stockUnit?.unitCategoryId);
    const perUnit = stockUnit ? `Per ${stockUnit.name}.` : undefined;
    const isService = product.type === 'service';
    // Only people who may edit this company's settings get the average cost.
    const showCost = settings?.averageCost !== undefined;
    // Once the company has stock moves of it, only moves change the cost.
    const costLocked = settings?.averageCostLocked ?? false;
    const sharedPrice = sharedPriceHere(product, company);
    const salePriceHint =
        sharedPrice !== null
            ? `Leave empty to use the shared price (${formatMoney(sharedPrice, company.currency, 4)}).`
            : product.salePrice !== null && product.priceCurrency
              ? `The shared price is in ${product.priceCurrency}, so ${company.name} has no price unless you set one.`
              : `Leave empty while there's no shared price: ${company.name} then has no price.`;

    return (
        <div className="flex flex-col gap-6">
            <div className="flex flex-col gap-1.5">
                <div className="flex flex-wrap items-center gap-2">
                    <Badge variant="outline">{company.name} only</Badge>
                    {!editable && <ViewOnlyBadge />}
                    <UnsavedBadge show={form.isDirty} />
                </div>
                <p className="text-sm text-muted-foreground">
                    {companySettingsText(company.name, { cost: showCost, reorderLevel: !isService })}
                </p>
            </div>
            <form onSubmit={onSubmit}>
                <fieldset disabled={!editable || locked} className="contents">
                    <div className="grid gap-4 md:grid-cols-2">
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
                        {margin !== undefined && (
                            <Field>
                                <FieldLabel htmlFor="margin">Margin</FieldLabel>
                                {/* An <output>, unlike a <p>, can take the label: a computed value, not an input. */}
                                <output id="margin" className="flex h-8 items-center tabular-nums">
                                    {margin
                                        ? `${formatMoney(margin.amount, company.currency, 4)} (${margin.percent}%)`
                                        : '—'}
                                </output>
                                <FieldDescription>
                                    {perUnit} The saved price here less the average cost, before tax.
                                </FieldDescription>
                            </Field>
                        )}
                        {showCost && (
                            <Field data-invalid={!!form.errors.average_cost}>
                                <FieldLabel htmlFor="average_cost">Average cost</FieldLabel>
                                <MoneyInput
                                    id="average_cost"
                                    scale={4}
                                    currency={company.currency}
                                    // Locked, it shows the cost as stored now; the form still sends the loaded one.
                                    value={costLocked ? (settings?.averageCost ?? '') : form.data.average_cost}
                                    onChange={(value) => form.setData('average_cost', value)}
                                    aria-invalid={!!form.errors.average_cost || undefined}
                                    readOnly={costLocked}
                                />
                                <FieldDescription>
                                    {perUnit}{' '}
                                    {costLocked
                                        ? 'Set by stock moves.'
                                        : 'The opening cost; stock moves will keep it up to date.'}
                                </FieldDescription>
                                <FieldError>{form.errors.average_cost}</FieldError>
                            </Field>
                        )}
                        {/* A Service has no stock: the server keeps any level it had as Stocked. */}
                        {!isService && (
                            <Field data-invalid={!!form.errors.reorder_level}>
                                <FieldLabel htmlFor="reorder_level">Reorder level</FieldLabel>
                                <QuantityInput
                                    id="reorder_level"
                                    unit={stockUnit?.name}
                                    value={form.data.reorder_level}
                                    onChange={(value) => form.setData('reorder_level', value)}
                                    aria-invalid={!!form.errors.reorder_level || undefined}
                                    placeholder="None"
                                />
                                <FieldError>{form.errors.reorder_level}</FieldError>
                            </Field>
                        )}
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
                    </div>
                    <EnterSubmits />
                </fieldset>
            </form>
        </div>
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

/** Archive or Restore for every company, in the record menu. */
function archiveItem(confirm: Confirm, url: string, product: ProductDetail): RecordMenuItem {
    const usedBy = product.usedBy.length > 0 ? `${usedByText(product.usedBy)} ` : '';
    return {
        key: 'archive',
        label: product.active ? 'Archive' : 'Restore',
        icon: product.active ? ArchiveIcon : ArchiveRestoreIcon,
        onSelect: confirmThenToggle(
            confirm,
            url,
            product.active,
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
        ),
    };
}

/** Hide here or Show here, for this company only, in the record menu. */
function hideItem(
    confirm: Confirm,
    url: string,
    { product, settings, company }: { product: ProductDetail; settings: CompanySettings; company: Company },
): RecordMenuItem {
    return {
        key: 'hide',
        label: settings.active ? 'Hide here' : 'Show here',
        icon: settings.active ? EyeOffIcon : EyeIcon,
        onSelect: confirmThenToggle(
            confirm,
            url,
            settings.active,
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
        ),
    };
}
