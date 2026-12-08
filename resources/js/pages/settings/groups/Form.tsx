import { Link, router, useForm } from '@inertiajs/react';
import { XIcon } from 'lucide-react';
import { useState } from 'react';
import { toast } from 'sonner';

import { useConfirm } from '@/components/confirm-dialog';
import { RecordPicker } from '@/components/fields/record-picker';
import { HistoryPanel } from '@/components/history-panel';
import { RecordHeader } from '@/components/record/record-header';
import { RecordPage } from '@/components/record/record-page';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from '@/components/ui/card';
import { Checkbox } from '@/components/ui/checkbox';
import { Field, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { useCan } from '@/hooks/use-can';
import { useUnsavedChanges } from '@/hooks/use-unsaved-changes';
import { AppLayout } from '@/layouts/app-layout';
import type { AppOption, Company, GroupSummary, HistoryEntry, PermissionOption, Person } from '@/types';

interface Props {
    company: Company;
    group: GroupSummary | null;
    groupPermissions: string[];
    implies: number[];
    members: Person[];
    candidates: Person[];
    groups: GroupSummary[];
    apps: AppOption[];
    permissions: PermissionOption[];
    history?: HistoryEntry[];
}

interface GroupData {
    name: string;
    app: string | null;
    level: number;
    permissions: string[];
    implies: number[];
}

const FORM_ID = 'group-form';

const appLabel = (apps: AppOption[], key: string) =>
    apps.find((app) => app.key === key)?.label ?? (key === 'general' ? 'General' : key);

const showError = (errors: Record<string, string>) => toast.error(Object.values(errors)[0]);

export default function GroupForm(props: Props) {
    const { company, group, groupPermissions, implies, groups, apps, permissions } = props;
    const base = `/${company.code}/settings/groups`;
    const title = group ? group.fullName : 'New group';
    const form = useForm<GroupData>({
        name: group?.name ?? '',
        app: group?.app ?? null,
        level: group?.level ?? 0,
        permissions: groupPermissions,
        implies,
    });
    useUnsavedChanges(form.isDirty);

    const submit = (event: React.FormEvent) => {
        event.preventDefault();
        // What was saved is the new starting point, so leaving afterwards doesn't warn.
        const onSuccess = () => form.setDefaults();
        if (group) {
            form.put(`${base}/${group.id}`, { preserveScroll: true, onSuccess });
        } else {
            form.post(base, { onSuccess });
        }
    };

    const togglePermission = (name: string, checked: boolean) =>
        form.setData(
            'permissions',
            checked ? [...form.data.permissions, name] : form.data.permissions.filter((item) => item !== name),
        );
    const appKeys = [...new Set(permissions.map((permission) => permission.app))];

    return (
        <AppLayout title={title} breadcrumbs={[{ label: title }]}>
            <RecordPage
                header={
                    <RecordHeader
                        title={title}
                        description={group?.isDefault && 'A default group: you can edit it, but not delete it.'}
                        actions={
                            <>
                                {group && !group.isDefault && (
                                    <DeleteGroup url={`${base}/${group.id}`} name={group.fullName} />
                                )}
                                <Button
                                    type="submit"
                                    form={FORM_ID}
                                    disabled={form.processing || (!!group && !form.isDirty)}
                                >
                                    {group ? 'Save group' : 'Create group'}
                                </Button>
                            </>
                        }
                    />
                }
                aside={group && <HistoryPanel history={props.history} timeZone={company.timezone} />}
            >
                <form id={FORM_ID} onSubmit={submit} className="flex flex-col gap-4">
                    <Card>
                        <CardHeader>
                            <CardTitle>Group</CardTitle>
                        </CardHeader>
                        <CardContent className="grid gap-4 md:grid-cols-3">
                            <Field data-invalid={!!form.errors.name}>
                                <FieldLabel htmlFor="name">Name</FieldLabel>
                                <Input
                                    id="name"
                                    value={form.data.name}
                                    onChange={(event) => form.setData('name', event.target.value)}
                                    aria-invalid={!!form.errors.name || undefined}
                                    required
                                />
                                <FieldError>{form.errors.name}</FieldError>
                            </Field>
                            <Field data-invalid={!!form.errors.app}>
                                <FieldLabel htmlFor="app">App</FieldLabel>
                                <NativeSelect
                                    id="app"
                                    value={form.data.app ?? ''}
                                    onChange={(event) => form.setData('app', event.target.value || null)}
                                >
                                    <NativeSelectOption value="">None (shown as a checkbox)</NativeSelectOption>
                                    {apps.map((app) => (
                                        <NativeSelectOption key={app.key} value={app.key}>
                                            {app.label}
                                        </NativeSelectOption>
                                    ))}
                                </NativeSelect>
                                <FieldError>{form.errors.app}</FieldError>
                            </Field>
                            <Field data-invalid={!!form.errors.level}>
                                <FieldLabel htmlFor="level">Level in the app</FieldLabel>
                                <Input
                                    id="level"
                                    type="number"
                                    min={0}
                                    max={99}
                                    value={form.data.level}
                                    onChange={(event) => form.setData('level', Number(event.target.value))}
                                    aria-invalid={!!form.errors.level || undefined}
                                />
                                <FieldError>{form.errors.level}</FieldError>
                            </Field>
                        </CardContent>
                    </Card>

                    <Card>
                        <CardHeader>
                            <CardTitle>Includes</CardTitle>
                            <CardDescription>
                                Members of this group also get everything these groups give.
                            </CardDescription>
                        </CardHeader>
                        <CardContent className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
                            {groups.map((other) => (
                                <Field key={other.id} orientation="horizontal">
                                    <Checkbox
                                        id={`implies-${other.id}`}
                                        checked={form.data.implies.includes(other.id)}
                                        onCheckedChange={(checked) =>
                                            form.setData(
                                                'implies',
                                                checked
                                                    ? [...form.data.implies, other.id]
                                                    : form.data.implies.filter((id) => id !== other.id),
                                            )
                                        }
                                    />
                                    <FieldLabel htmlFor={`implies-${other.id}`}>{other.fullName}</FieldLabel>
                                </Field>
                            ))}
                        </CardContent>
                    </Card>

                    <Card>
                        <CardHeader>
                            <CardTitle>Permissions</CardTitle>
                            {form.errors.permissions && (
                                <CardDescription className="text-destructive">
                                    {form.errors.permissions}
                                </CardDescription>
                            )}
                        </CardHeader>
                        <CardContent className="grid gap-6 md:grid-cols-2">
                            {appKeys.map((app) => {
                                const appPermissions = permissions.filter((permission) => permission.app === app);
                                const allChecked = appPermissions.every((p) => form.data.permissions.includes(p.name));

                                return (
                                    <div key={app} className="flex flex-col gap-2">
                                        <Field orientation="horizontal">
                                            <Checkbox
                                                id={`app-all-${app}`}
                                                checked={allChecked}
                                                onCheckedChange={(checked) => {
                                                    const names = appPermissions.map((p) => p.name);
                                                    const rest = form.data.permissions.filter(
                                                        (n) => !names.includes(n),
                                                    );
                                                    form.setData('permissions', checked ? [...rest, ...names] : rest);
                                                }}
                                            />
                                            <FieldLabel htmlFor={`app-all-${app}`} className="font-medium">
                                                {appLabel(apps, app)}
                                            </FieldLabel>
                                        </Field>
                                        <div className="flex flex-col gap-2 pl-6">
                                            {appPermissions.map((permission) => (
                                                <Field key={permission.name} orientation="horizontal">
                                                    <Checkbox
                                                        id={`perm-${permission.name}`}
                                                        checked={form.data.permissions.includes(permission.name)}
                                                        onCheckedChange={(checked) =>
                                                            togglePermission(permission.name, checked)
                                                        }
                                                    />
                                                    <FieldLabel
                                                        htmlFor={`perm-${permission.name}`}
                                                        className="font-normal"
                                                    >
                                                        {permission.label}
                                                    </FieldLabel>
                                                </Field>
                                            ))}
                                        </div>
                                    </div>
                                );
                            })}
                        </CardContent>
                    </Card>
                </form>

                {group && <Members {...props} group={group} />}
            </RecordPage>
        </AppLayout>
    );
}

function DeleteGroup({ url, name }: { url: string; name: string }) {
    const confirm = useConfirm();

    const destroy = async () => {
        const confirmed = await confirm({
            title: `Delete ${name}?`,
            description: "Its members lose the permissions it gave them. This can't be undone.",
            confirmLabel: 'Delete group',
            destructive: true,
        });
        if (confirmed) {
            router.delete(url, { onError: showError });
        }
    };

    return (
        <Button type="button" variant="destructive" onClick={destroy}>
            Delete group
        </Button>
    );
}

function Members({ company, group, members, candidates }: Props & { group: GroupSummary }) {
    const can = useCan();
    const confirm = useConfirm();
    const canManage = can('users:manage');
    const url = `/${company.code}/settings/groups/${group.id}/members`;
    const [userId, setUserId] = useState<number | null>(null);
    const [processing, setProcessing] = useState(false);
    const options = candidates.map((candidate) => ({
        value: candidate.id,
        label: candidate.name,
        description: candidate.email,
    }));

    const add = () => {
        if (userId === null) {
            return;
        }
        router.post(
            url,
            { user_id: userId },
            {
                preserveScroll: true,
                onStart: () => setProcessing(true),
                onFinish: () => setProcessing(false),
                onSuccess: () => setUserId(null),
                onError: showError,
            },
        );
    };

    const remove = async (member: Person) => {
        const confirmed = await confirm({
            title: `Remove ${member.name} from ${group.fullName}?`,
            description:
                'They lose the permissions this group gives them, unless another of their groups gives them too.',
            confirmLabel: 'Remove',
            destructive: true,
        });
        if (confirmed) {
            router.delete(`${url}/${member.id}`, { preserveScroll: true, onError: showError });
        }
    };

    return (
        <Card>
            <CardHeader>
                <CardTitle>Members</CardTitle>
                <CardDescription>
                    {members.length === 1 ? '1 person is' : `${members.length} people are`} directly in this group.
                </CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-3">
                {members.map((member) => (
                    <div key={member.id} className="flex items-center justify-between gap-2 text-sm">
                        <Link
                            href={`/${company.code}/settings/users/${member.id}`}
                            className="grid leading-tight hover:underline"
                        >
                            <span className="font-medium">{member.name}</span>
                            <span className="text-muted-foreground">{member.email}</span>
                        </Link>
                        {canManage && (
                            <Button
                                variant="ghost"
                                size="icon-sm"
                                aria-label={`Remove ${member.name}`}
                                onClick={() => remove(member)}
                            >
                                <XIcon />
                            </Button>
                        )}
                    </div>
                ))}
            </CardContent>
            {canManage && candidates.length > 0 && (
                <CardFooter className="gap-2">
                    <RecordPicker
                        aria-label="Person to add"
                        placeholder="Find a person…"
                        emptyText="Nobody matches."
                        options={options}
                        value={userId}
                        onChange={setUserId}
                        className="flex-1"
                    />
                    <Button variant="outline" onClick={add} disabled={userId === null || processing}>
                        Add member
                    </Button>
                </CardFooter>
            )}
        </Card>
    );
}
