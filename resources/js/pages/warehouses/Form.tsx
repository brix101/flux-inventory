import { Link, useForm } from '@inertiajs/react';
import { ArchiveIcon, ArchiveRestoreIcon, PlusIcon } from 'lucide-react';

import { useConfirm, type Confirm } from '@/components/confirm-dialog';
import { HistoryPanel } from '@/components/history-panel';
import { RecordHeader } from '@/components/record/record-header';
import { RecordMenu, confirmThenToggle, type RecordMenuItem } from '@/components/record/record-menu';
import { RECORD_CARD, RECORD_CARD_HEADER, RecordPage } from '@/components/record/record-page';
import { EnterSubmits, SaveActions, UnsavedBadge } from '@/components/record/save-actions';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Field, FieldDescription, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { useCan } from '@/hooks/use-can';
import { useOnePartSave } from '@/hooks/use-record-save';
import { AppLayout } from '@/layouts/app-layout';
import type { Company, HistoryEntry } from '@/types';
import type { WarehouseDetail, WarehouseLocation } from '@/types/locations';

interface Props {
    company: Company;
    warehouse: WarehouseDetail | null;
    /** Its locations, the main one first, archived ones too. */
    locations: WarehouseLocation[];
    history?: HistoryEntry[];
}

interface WarehouseData {
    name: string;
    code: string;
}

export default function WarehouseForm(props: Props) {
    const { warehouse } = props;
    const title = warehouse ? warehouse.name : 'New warehouse';

    return (
        <AppLayout title={title} breadcrumbs={[{ label: title }]}>
            {/* A new form state per warehouse: after creating, the page opens on the saved warehouse. */}
            <WarehouseRecord key={warehouse?.id ?? 'new'} {...props} title={title} />
        </AppLayout>
    );
}

function WarehouseRecord({ company, warehouse, locations, history, title }: Props & { title: string }) {
    const can = useCan();
    const confirm = useConfirm();
    const base = `/${company.code}/warehouses`;
    const locationsPath = `/${company.code}/locations`;
    const editable = warehouse ? can('locations:edit') : can('locations:create');
    const form = useForm<WarehouseData>({
        name: warehouse?.name ?? '',
        code: warehouse?.code ?? '',
    });

    const { record, save, submit } = useOnePartSave(form, {
        editable,
        createUrl: base,
        updateUrl: warehouse && `${base}/${warehouse.id}`,
    });

    return (
        <RecordPage
            header={
                <RecordHeader
                    title={title}
                    description={
                        warehouse?.isMain ? "The company's main warehouse: it holds the main location." : undefined
                    }
                    actions={
                        <>
                            {editable && (
                                <SaveActions
                                    isNew={!warehouse}
                                    dirty={record.dirty}
                                    running={record.running}
                                    onSave={save}
                                    onDiscard={record.discard}
                                />
                            )}
                            {warehouse && (
                                <RecordMenu
                                    disabled={record.running}
                                    items={[
                                        can('locations:edit') &&
                                            archiveItem(confirm, `${base}/${warehouse.id}/archive`, warehouse),
                                    ]}
                                />
                            )}
                        </>
                    }
                />
            }
            aside={warehouse && <HistoryPanel history={history} timeZone={company.timezone} />}
        >
            <Card className={RECORD_CARD}>
                <CardHeader className={RECORD_CARD_HEADER}>
                    <CardTitle className="flex flex-wrap items-center gap-2">
                        Warehouse
                        {warehouse && !warehouse.active && <Badge variant="outline">Archived</Badge>}
                        <UnsavedBadge show={form.isDirty} />
                    </CardTitle>
                    <CardDescription>This company's own: other companies have their own warehouses.</CardDescription>
                </CardHeader>
                <form onSubmit={submit}>
                    <fieldset disabled={!editable || record.running} className="contents">
                        <CardContent className="grid gap-4 md:grid-cols-2">
                            <Field data-invalid={!!form.errors.name}>
                                <FieldLabel htmlFor="name">Name</FieldLabel>
                                <Input
                                    id="name"
                                    value={form.data.name}
                                    onChange={(event) => form.setData('name', event.target.value)}
                                    aria-invalid={!!form.errors.name || undefined}
                                    maxLength={100}
                                    placeholder="North warehouse"
                                    required
                                />
                                <FieldError>{form.errors.name}</FieldError>
                            </Field>
                            <Field data-invalid={!!form.errors.code}>
                                <FieldLabel htmlFor="code">Code</FieldLabel>
                                <Input
                                    id="code"
                                    value={form.data.code}
                                    onChange={(event) =>
                                        form.setData('code', event.target.value.toUpperCase().replace(/[^A-Z0-9]/g, ''))
                                    }
                                    aria-invalid={!!form.errors.code || undefined}
                                    maxLength={8}
                                    placeholder="NW"
                                    autoComplete="off"
                                    required
                                />
                                <FieldDescription>
                                    1 to 8 capital letters or digits, unique in this company. It starts its locations'
                                    names: {form.data.code || 'NW'}/Shelf A.
                                </FieldDescription>
                                <FieldError>{form.errors.code}</FieldError>
                            </Field>
                        </CardContent>
                        <EnterSubmits />
                    </fieldset>
                </form>
            </Card>

            {warehouse && (
                <Card className={RECORD_CARD}>
                    <CardHeader className={RECORD_CARD_HEADER}>
                        <CardTitle>Locations</CardTitle>
                        <CardDescription>
                            {locations.length === 0
                                ? 'No locations yet: add one so it can hold stock.'
                                : 'The places in this warehouse that hold stock.'}
                        </CardDescription>
                    </CardHeader>
                    <CardContent className="grid gap-3">
                        {locations.length > 0 && (
                            <ul className="grid gap-1 text-sm">
                                {locations.map((location) => (
                                    <li key={location.id} className="flex items-center gap-2">
                                        <Link
                                            href={`${locationsPath}/${location.id}`}
                                            className="font-medium hover:underline"
                                        >
                                            {location.fullName}
                                        </Link>
                                        {location.isMain && <Badge variant="outline">Main</Badge>}
                                        {!location.active && <Badge variant="outline">Archived</Badge>}
                                    </li>
                                ))}
                            </ul>
                        )}
                        {warehouse.active && can('locations:create') && (
                            <div>
                                <Button
                                    variant="outline"
                                    size="sm"
                                    render={<Link href={`${locationsPath}/create?warehouse=${warehouse.id}`} />}
                                >
                                    <PlusIcon />
                                    New location
                                </Button>
                            </div>
                        )}
                    </CardContent>
                </Card>
            )}
        </RecordPage>
    );
}

/** Archive or Restore, in the record menu: off, with the reason, when it can't be archived now. */
function archiveItem(confirm: Confirm, url: string, warehouse: WarehouseDetail): RecordMenuItem {
    const blocked = warehouse.active ? warehouse.archiveBlocker : null;
    const toggle = confirmThenToggle(
        confirm,
        url,
        warehouse.active,
        warehouse.active
            ? {
                  title: `Archive ${warehouse.name}?`,
                  description: 'It leaves the pickers. It still opens and keeps its history, and you can restore it.',
                  confirmLabel: 'Archive',
                  destructive: true,
              }
            : {
                  title: `Restore ${warehouse.name}?`,
                  description: 'Its locations stay archived until you restore them one by one.',
                  confirmLabel: 'Restore',
              },
    );

    return {
        key: 'archive',
        label: warehouse.active ? 'Archive' : 'Restore',
        icon: warehouse.active ? ArchiveIcon : ArchiveRestoreIcon,
        disabled: Boolean(blocked),
        hint: blocked || undefined,
        onSelect: toggle,
    };
}
