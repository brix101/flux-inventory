import { Link, router, useForm } from '@inertiajs/react';
import { toast } from 'sonner';

import { useConfirm } from '@/components/confirm-dialog';
import { HistoryPanel } from '@/components/history-panel';
import { RecordHeader } from '@/components/record/record-header';
import { RecordPage } from '@/components/record/record-page';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Field, FieldDescription, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { useCan } from '@/hooks/use-can';
import { useUnsavedChanges } from '@/hooks/use-unsaved-changes';
import { AppLayout } from '@/layouts/app-layout';
import type { Company, HistoryEntry } from '@/types';
import type { LocationDetail, WarehouseOption } from '@/types/locations';

interface Props {
    company: Company;
    location: LocationDetail | null;
    /** The active warehouses, plus the location's own when archived. */
    warehouses: WarehouseOption[];
    /** The warehouse picked first: the location's, or `?warehouse=` on a new one. */
    warehouseId: number | null;
    history?: HistoryEntry[];
}

interface LocationData {
    name: string;
    warehouse_id: number;
}

const FORM_ID = 'location-form';

/** Errors on the record itself (archive, delete) have no field to sit next to, so they show as a toast. */
function showRecordError(errors: Record<string, string>) {
    const message = errors.location ?? errors.warehouse_id;
    if (message) {
        toast.error(message);
    }
}

export default function LocationForm({ company, location, warehouses, warehouseId, history }: Props) {
    const can = useCan();
    const base = `/${company.code}/locations`;
    const title = location ? location.fullName : 'New location';
    const editable = location ? can('locations:edit') : can('locations:create');
    const form = useForm<LocationData>({
        name: location?.name ?? '',
        warehouse_id: warehouseId ?? warehouses[0]?.id ?? 0,
    });
    useUnsavedChanges(form.isDirty);
    // Moving to another warehouse needs a location never used; the main one stays put.
    const warehouseFixed = !editable || (location !== null && (location.used || location.isMain));

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        const onSuccess = () => form.setDefaults();
        if (location) {
            form.put(`${base}/${location.id}`, {
                preserveScroll: true,
                onSuccess,
                // "This location just changed" has no field: show it as a toast.
                onError: (errors) => errors.location && toast.error(errors.location),
            });
        } else {
            form.post(base, { onSuccess });
        }
    };

    return (
        <AppLayout title={title} breadcrumbs={[{ label: title }]}>
            <RecordPage
                header={
                    <RecordHeader
                        title={title}
                        description={location && describe(location)}
                        actions={
                            <>
                                {location && can('locations:delete') && !location.used && !location.isMain && (
                                    <DeleteLocation base={base} location={location} />
                                )}
                                {location && can('locations:edit') && (
                                    <ArchiveToggle url={`${base}/${location.id}/archive`} location={location} />
                                )}
                                {editable && (
                                    <Button
                                        type="submit"
                                        form={FORM_ID}
                                        disabled={form.processing || (!!location && !form.isDirty)}
                                    >
                                        {location ? 'Save location' : 'Create location'}
                                    </Button>
                                )}
                            </>
                        }
                    />
                }
                aside={location && <HistoryPanel history={history} timeZone={company.timezone} />}
            >
                <form id={FORM_ID} onSubmit={submit}>
                    <Card>
                        <CardHeader>
                            <CardTitle className="flex items-center gap-2">
                                Location
                                {location?.isMain && <Badge variant="outline">Main</Badge>}
                                {location && !location.active && <Badge variant="outline">Archived</Badge>}
                            </CardTitle>
                            <CardDescription>
                                {location ? (
                                    <>
                                        In{' '}
                                        <Link
                                            href={`/${company.code}/warehouses/${location.warehouseId}`}
                                            className="underline underline-offset-4"
                                        >
                                            {location.warehouseName}
                                        </Link>
                                        {location.productCount !== undefined &&
                                            location.productCount > 0 &&
                                            ` · ${location.productCount} ${location.productCount === 1 ? 'product' : 'products'} in stock`}
                                    </>
                                ) : (
                                    'A place in a warehouse that holds stock, shown as "WH/Shelf A".'
                                )}
                            </CardDescription>
                        </CardHeader>
                        <CardContent className="grid gap-4 md:grid-cols-2">
                            <Field data-invalid={!!form.errors.warehouse_id}>
                                <FieldLabel htmlFor="warehouse_id">Warehouse</FieldLabel>
                                <NativeSelect
                                    id="warehouse_id"
                                    value={form.data.warehouse_id}
                                    onChange={(event) => form.setData('warehouse_id', Number(event.target.value))}
                                    aria-invalid={!!form.errors.warehouse_id || undefined}
                                    disabled={warehouseFixed}
                                >
                                    {warehouses.map((warehouse) => (
                                        <NativeSelectOption key={warehouse.id} value={warehouse.id}>
                                            {warehouse.name} ({warehouse.code}){warehouse.active ? '' : ' · archived'}
                                        </NativeSelectOption>
                                    ))}
                                </NativeSelect>
                                {location && editable && warehouseFixed && (
                                    <FieldDescription>
                                        {location.isMain
                                            ? 'The main location stays in the main warehouse.'
                                            : 'Stock has been kept here, so it stays in its warehouse.'}
                                    </FieldDescription>
                                )}
                                <FieldError>{form.errors.warehouse_id}</FieldError>
                            </Field>
                            <Field data-invalid={!!form.errors.name}>
                                <FieldLabel htmlFor="name">Name</FieldLabel>
                                <Input
                                    id="name"
                                    value={form.data.name}
                                    onChange={(event) => form.setData('name', event.target.value)}
                                    aria-invalid={!!form.errors.name || undefined}
                                    maxLength={100}
                                    placeholder="Shelf A"
                                    disabled={!editable}
                                    required
                                />
                                <FieldDescription>Unique in its warehouse.</FieldDescription>
                                <FieldError>{form.errors.name}</FieldError>
                            </Field>
                        </CardContent>
                    </Card>
                </form>
                {!location && warehouses.length === 0 && (
                    <p className="text-sm text-muted-foreground">Every warehouse is archived. Restore one first.</p>
                )}
            </RecordPage>
        </AppLayout>
    );
}

function describe(location: LocationDetail): string | undefined {
    if (location.isMain) {
        return "The company's main location: it can't be archived or deleted.";
    }
    if (!location.active) {
        return 'Archived: it no longer shows in the stock pickers.';
    }
    return undefined;
}

function ArchiveToggle({ url, location }: { url: string; location: LocationDetail }) {
    const confirm = useConfirm();
    const blocked = location.active ? location.archiveBlocker : null;
    const restoreBlocked = !location.active && !location.warehouseActive;

    const toggle = async () => {
        const confirmed = await confirm(
            location.active
                ? {
                      title: `Archive ${location.fullName}?`,
                      description:
                          'It leaves the stock pickers and the list. It still opens and keeps its history and moves, and you can restore it.',
                      confirmLabel: 'Archive',
                      destructive: true,
                  }
                : {
                      title: `Restore ${location.fullName}?`,
                      description: 'It can hold stock again.',
                      confirmLabel: 'Restore',
                  },
        );
        if (!confirmed) return;
        const options = { preserveScroll: true, onError: showRecordError };
        if (location.active) {
            router.post(url, {}, options);
        } else {
            router.delete(url, options);
        }
    };

    return (
        <Button
            type="button"
            variant="outline"
            onClick={toggle}
            disabled={Boolean(blocked) || restoreBlocked}
            title={blocked ?? (restoreBlocked ? `${location.warehouseName} is archived. Restore it first.` : undefined)}
        >
            {location.active ? 'Archive' : 'Restore'}
        </Button>
    );
}

function DeleteLocation({ base, location }: { base: string; location: LocationDetail }) {
    const confirm = useConfirm();

    const destroy = async () => {
        const confirmed = await confirm({
            title: `Delete ${location.fullName}?`,
            description: "It has never held stock, so nothing points at it. This can't be undone.",
            confirmLabel: 'Delete location',
            destructive: true,
        });
        if (confirmed) {
            router.delete(`${base}/${location.id}`, { onError: showRecordError });
        }
    };

    return (
        <Button type="button" variant="destructive" onClick={destroy}>
            Delete
        </Button>
    );
}
