import { Link, useForm } from '@inertiajs/react';
import { ArchiveIcon, ArchiveRestoreIcon, Trash2Icon } from 'lucide-react';
import { toast } from 'sonner';

import { useConfirm, type Confirm } from '@/components/confirm-dialog';
import { HistoryPanel } from '@/components/history-panel';
import { RecordHeader } from '@/components/record/record-header';
import { RecordMenu, confirmThenDelete, confirmThenToggle, type RecordMenuItem } from '@/components/record/record-menu';
import { RECORD_CARD, RECORD_CARD_HEADER, RecordPage } from '@/components/record/record-page';
import { EnterSubmits, SaveActions, UnsavedBadge } from '@/components/record/save-actions';
import { Badge } from '@/components/ui/badge';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Field, FieldDescription, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { useCan } from '@/hooks/use-can';
import { useOnePartSave } from '@/hooks/use-record-save';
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

/** Errors on the record itself (delete) have no field to sit next to, so they show as a toast. */
function showRecordError(errors: Record<string, string>) {
    const message = errors.location ?? errors.warehouse_id;
    if (message) {
        toast.error(message);
    }
}

export default function LocationForm(props: Props) {
    const { location } = props;
    const title = location ? location.fullName : 'New location';

    return (
        <AppLayout title={title} breadcrumbs={[{ label: title }]}>
            {/* A new form state per location: after creating, the page opens on the saved location. */}
            <LocationRecord key={location?.id ?? 'new'} {...props} title={title} />
        </AppLayout>
    );
}

function LocationRecord({ company, location, warehouses, warehouseId, history, title }: Props & { title: string }) {
    const can = useCan();
    const confirm = useConfirm();
    const base = `/${company.code}/locations`;
    const editable = location ? can('locations:edit') : can('locations:create');
    const form = useForm<LocationData>({
        name: location?.name ?? '',
        warehouse_id: warehouseId ?? warehouses[0]?.id ?? 0,
    });
    // Moving to another warehouse needs a location never used; the main one stays put.
    const warehouseFixed = location !== null && (location.used || location.isMain);

    const { record, save, submit } = useOnePartSave(form, {
        editable,
        createUrl: base,
        updateUrl: location && `${base}/${location.id}`,
        // "This location just changed" has no field: show it as a toast.
        onError: (errors) => errors.location && toast.error(errors.location),
    });

    return (
        <RecordPage
            header={
                <RecordHeader
                    title={title}
                    description={location && describe(location)}
                    actions={
                        <>
                            {editable && (
                                <SaveActions
                                    isNew={!location}
                                    dirty={record.dirty}
                                    running={record.running}
                                    onSave={save}
                                    onDiscard={record.discard}
                                />
                            )}
                            {location && (
                                <RecordMenu
                                    disabled={record.running}
                                    items={[
                                        can('locations:edit') &&
                                            archiveItem(confirm, `${base}/${location.id}/archive`, location),
                                        can('locations:delete') &&
                                            !location.used &&
                                            !location.isMain &&
                                            deleteItem(confirm, `${base}/${location.id}`, location),
                                    ]}
                                />
                            )}
                        </>
                    }
                />
            }
            aside={location && <HistoryPanel history={history} timeZone={company.timezone} />}
        >
            <Card className={RECORD_CARD}>
                <CardHeader className={RECORD_CARD_HEADER}>
                    <CardTitle className="flex flex-wrap items-center gap-2">
                        Location
                        {location?.isMain && <Badge variant="outline">Main</Badge>}
                        {location && !location.active && <Badge variant="outline">Archived</Badge>}
                        <UnsavedBadge show={form.isDirty} />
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
                <form onSubmit={submit}>
                    <fieldset disabled={!editable || record.running} className="contents">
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
                                    required
                                />
                                <FieldDescription>Unique in its warehouse.</FieldDescription>
                                <FieldError>{form.errors.name}</FieldError>
                            </Field>
                        </CardContent>
                        <EnterSubmits />
                    </fieldset>
                </form>
            </Card>
            {!location && warehouses.length === 0 && (
                <p className="text-sm text-muted-foreground">Every warehouse is archived. Restore one first.</p>
            )}
        </RecordPage>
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

/** Archive or Restore, in the record menu: off, with the reason, when it can't be done now. */
function archiveItem(confirm: Confirm, url: string, location: LocationDetail): RecordMenuItem {
    const blocked = location.active
        ? location.archiveBlocker
        : location.warehouseActive
          ? null
          : `${location.warehouseName} is archived. Restore it first.`;
    const toggle = confirmThenToggle(
        confirm,
        url,
        location.active,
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

    return {
        key: 'archive',
        label: location.active ? 'Archive' : 'Restore',
        icon: location.active ? ArchiveIcon : ArchiveRestoreIcon,
        disabled: Boolean(blocked),
        hint: blocked || undefined,
        onSelect: toggle,
    };
}

/** Delete, in the record menu: only for a location that never held stock. */
function deleteItem(confirm: Confirm, url: string, location: LocationDetail): RecordMenuItem {
    return {
        key: 'delete',
        label: 'Delete',
        icon: Trash2Icon,
        variant: 'destructive',
        onSelect: confirmThenDelete(
            confirm,
            url,
            {
                title: `Delete ${location.fullName}?`,
                description: "It has never held stock, so nothing points at it. This can't be undone.",
                confirmLabel: 'Delete',
                destructive: true,
            },
            showRecordError,
        ),
    };
}
