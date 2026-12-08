import { Link, router, useForm } from '@inertiajs/react';
import { PlusIcon } from 'lucide-react';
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
import { useCan } from '@/hooks/use-can';
import { useUnsavedChanges } from '@/hooks/use-unsaved-changes';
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

const FORM_ID = 'warehouse-form';

function showRecordError(errors: Record<string, string>) {
    if (errors.warehouse) {
        toast.error(errors.warehouse);
    }
}

export default function WarehouseForm({ company, warehouse, locations, history }: Props) {
    const can = useCan();
    const base = `/${company.code}/warehouses`;
    const locationsPath = `/${company.code}/locations`;
    const title = warehouse ? warehouse.name : 'New warehouse';
    const editable = warehouse ? can('locations:edit') : can('locations:create');
    const form = useForm<WarehouseData>({
        name: warehouse?.name ?? '',
        code: warehouse?.code ?? '',
    });
    useUnsavedChanges(form.isDirty);

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        const onSuccess = () => form.setDefaults();
        if (warehouse) {
            form.put(`${base}/${warehouse.id}`, { preserveScroll: true, onSuccess });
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
                        description={
                            warehouse?.isMain ? "The company's main warehouse: it holds the main location." : undefined
                        }
                        actions={
                            <>
                                {warehouse && can('locations:edit') && (
                                    <ArchiveToggle url={`${base}/${warehouse.id}/archive`} warehouse={warehouse} />
                                )}
                                {editable && (
                                    <Button
                                        type="submit"
                                        form={FORM_ID}
                                        disabled={form.processing || (!!warehouse && !form.isDirty)}
                                    >
                                        {warehouse ? 'Save warehouse' : 'Create warehouse'}
                                    </Button>
                                )}
                            </>
                        }
                    />
                }
                aside={warehouse && <HistoryPanel history={history} timeZone={company.timezone} />}
            >
                <form id={FORM_ID} onSubmit={submit}>
                    <Card>
                        <CardHeader>
                            <CardTitle className="flex items-center gap-2">
                                Warehouse
                                {warehouse && !warehouse.active && <Badge variant="outline">Archived</Badge>}
                            </CardTitle>
                            <CardDescription>
                                This company's own: other companies have their own warehouses.
                            </CardDescription>
                        </CardHeader>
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
                                    disabled={!editable}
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
                                    disabled={!editable}
                                    required
                                />
                                <FieldDescription>
                                    1 to 8 capital letters or digits, unique in this company. It starts its locations'
                                    names: {form.data.code || 'NW'}/Shelf A.
                                </FieldDescription>
                                <FieldError>{form.errors.code}</FieldError>
                            </Field>
                        </CardContent>
                    </Card>
                </form>

                {warehouse && (
                    <Card>
                        <CardHeader>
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
        </AppLayout>
    );
}

function ArchiveToggle({ url, warehouse }: { url: string; warehouse: WarehouseDetail }) {
    const confirm = useConfirm();
    const blocked = warehouse.active ? warehouse.archiveBlocker : null;

    const toggle = async () => {
        const confirmed = await confirm(
            warehouse.active
                ? {
                      title: `Archive ${warehouse.name}?`,
                      description:
                          'It leaves the pickers. It still opens and keeps its history, and you can restore it.',
                      confirmLabel: 'Archive',
                      destructive: true,
                  }
                : {
                      title: `Restore ${warehouse.name}?`,
                      description: 'Its locations stay archived until you restore them one by one.',
                      confirmLabel: 'Restore',
                  },
        );
        if (!confirmed) return;
        const options = { preserveScroll: true, onError: showRecordError };
        if (warehouse.active) {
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
            disabled={Boolean(blocked)}
            title={blocked ?? undefined}
        >
            {warehouse.active ? 'Archive' : 'Restore'}
        </Button>
    );
}
