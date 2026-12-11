import { Link, router, useForm } from '@inertiajs/react';
import { Trash2Icon, XIcon } from 'lucide-react';
import { Fragment, useState } from 'react';
import { toast } from 'sonner';

import { useConfirm, type Confirm } from '@/components/confirm-dialog';
import { MoneyInput } from '@/components/fields/money-input';
import { RecordPicker } from '@/components/fields/record-picker';
import { HistoryPanel } from '@/components/history-panel';
import { RecordHeader } from '@/components/record/record-header';
import { RecordMenu, confirmThenDelete, type RecordMenuItem } from '@/components/record/record-menu';
import { RECORD_CARD, RECORD_CARD_HEADER, RecordPage } from '@/components/record/record-page';
import { EnterSubmits, SaveActions, UnsavedBadge } from '@/components/record/save-actions';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from '@/components/ui/card';
import { Checkbox } from '@/components/ui/checkbox';
import { Field, FieldDescription, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { useCan } from '@/hooks/use-can';
import { useOnePartSave } from '@/hooks/use-record-save';
import { AppLayout } from '@/layouts/app-layout';
import type { AppOption, Company, GroupSummary, HistoryEntry, PermissionOption, Person } from '@/types';

interface Props {
    company: Company;
    group: GroupSummary | null;
    /** The group's PO approval limit with 2 decimals, or `null` for no limit. */
    poApprovalLimit: string | null;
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
    /** `''` is no limit. */
    po_approval_limit: string;
}

/** The permission a group's PO approval limit goes with. */
const APPROVE_POS = 'purchase-orders:approve';

const appLabel = (apps: AppOption[], key: string) =>
    apps.find((app) => app.key === key)?.label ?? (key === 'general' ? 'General' : key);

const showError = (errors: Record<string, string>) => toast.error(Object.values(errors)[0]);

export default function GroupForm(props: Props) {
    const { group } = props;
    const title = group ? group.fullName : 'New group';

    return (
        <AppLayout title={title} breadcrumbs={[{ label: title }]}>
            {/* A new form state per group: after creating, the page opens on the saved group. */}
            <GroupRecord key={group?.id ?? 'new'} {...props} title={title} />
        </AppLayout>
    );
}

/** Kept in one order, so ticking a box off and on again leaves nothing to save. */
const sortedNames = (names: string[]) => [...names].sort();
const sortedIds = (ids: number[]) => [...ids].sort((a, b) => a - b);

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

function GroupRecord(props: Props & { title: string }) {
    const { company, group, poApprovalLimit, groupPermissions, implies, groups, apps, permissions, title } = props;
    const confirm = useConfirm();
    const base = `/${company.code}/settings/groups`;
    const initial: GroupData = {
        name: group?.name ?? '',
        app: group?.app ?? null,
        level: group?.level ?? 0,
        permissions: sortedNames(groupPermissions),
        implies: sortedIds(implies),
        po_approval_limit: poApprovalLimit ?? '',
    };
    const form = useForm<GroupData>(initial);
    // What was loaded or last saved (the form's defaults), for each card's "Unsaved changes".
    const [saved, setSaved] = useState(initial);

    const { record, save, submit } = useOnePartSave(form, {
        editable: true,
        createUrl: base,
        updateUrl: group && `${base}/${group.id}`,
        onSaved: setSaved,
    });

    const locked = record.running;
    const groupChanged =
        form.data.name !== saved.name || form.data.app !== saved.app || form.data.level !== saved.level;
    const togglePermission = (name: string, checked: boolean) =>
        form.setData(
            'permissions',
            sortedNames(
                checked ? [...form.data.permissions, name] : form.data.permissions.filter((item) => item !== name),
            ),
        );
    const appKeys = [...new Set(permissions.map((permission) => permission.app))];

    return (
        <RecordPage
            header={
                <RecordHeader
                    title={title}
                    description={group?.isDefault && 'A default group: you can edit it, but not delete it.'}
                    actions={
                        <>
                            <SaveActions
                                isNew={!group}
                                dirty={record.dirty}
                                running={record.running}
                                onSave={save}
                                onDiscard={record.discard}
                            />
                            {group && (
                                <RecordMenu
                                    disabled={record.running}
                                    items={[!group.isDefault && deleteItem(confirm, `${base}/${group.id}`, group)]}
                                />
                            )}
                        </>
                    }
                />
            }
            aside={group && <HistoryPanel history={props.history} timeZone={company.timezone} />}
        >
            <form onSubmit={submit} className="flex flex-col gap-4">
                <fieldset disabled={locked} className="contents">
                    <Card className={RECORD_CARD}>
                        <CardHeader className={RECORD_CARD_HEADER}>
                            <CardTitle className="flex flex-wrap items-center gap-2">
                                Group
                                <UnsavedBadge show={groupChanged} />
                            </CardTitle>
                        </CardHeader>
                        <CardContent className="grid gap-4 md:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_8rem]">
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

                    <Card className={RECORD_CARD}>
                        <CardHeader className={RECORD_CARD_HEADER}>
                            <CardTitle className="flex flex-wrap items-center gap-2">
                                Includes
                                <UnsavedBadge show={!same(form.data.implies, saved.implies)} />
                            </CardTitle>
                            <CardDescription>
                                Members of this group also get everything these groups give.
                            </CardDescription>
                            {form.errors.implies && (
                                <CardDescription className="text-destructive">{form.errors.implies}</CardDescription>
                            )}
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
                                                sortedIds(
                                                    checked
                                                        ? [...form.data.implies, other.id]
                                                        : form.data.implies.filter((id) => id !== other.id),
                                                ),
                                            )
                                        }
                                        disabled={locked}
                                    />
                                    <FieldLabel htmlFor={`implies-${other.id}`}>{other.fullName}</FieldLabel>
                                </Field>
                            ))}
                        </CardContent>
                    </Card>

                    <Card className={RECORD_CARD}>
                        <CardHeader className={RECORD_CARD_HEADER}>
                            <CardTitle className="flex flex-wrap items-center gap-2">
                                Permissions
                                <UnsavedBadge
                                    show={
                                        !same(form.data.permissions, saved.permissions) ||
                                        form.data.po_approval_limit !== saved.po_approval_limit
                                    }
                                />
                            </CardTitle>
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
                                                    form.setData(
                                                        'permissions',
                                                        sortedNames(checked ? [...rest, ...names] : rest),
                                                    );
                                                }}
                                                disabled={locked}
                                            />
                                            <FieldLabel htmlFor={`app-all-${app}`} className="font-medium">
                                                {appLabel(apps, app)}
                                            </FieldLabel>
                                        </Field>
                                        <div className="flex flex-col gap-2 pl-6">
                                            {appPermissions.map((permission) => (
                                                <Fragment key={permission.name}>
                                                    <Field orientation="horizontal">
                                                        <Checkbox
                                                            id={`perm-${permission.name}`}
                                                            checked={form.data.permissions.includes(permission.name)}
                                                            onCheckedChange={(checked) =>
                                                                togglePermission(permission.name, checked)
                                                            }
                                                            disabled={locked}
                                                        />
                                                        <FieldLabel
                                                            htmlFor={`perm-${permission.name}`}
                                                            className="font-normal"
                                                        >
                                                            {permission.label}
                                                        </FieldLabel>
                                                    </Field>
                                                    {permission.name === APPROVE_POS && (
                                                        <ApprovalLimitField
                                                            value={form.data.po_approval_limit}
                                                            onChange={(value) =>
                                                                form.setData('po_approval_limit', value)
                                                            }
                                                            approves={form.data.permissions.includes(APPROVE_POS)}
                                                            error={form.errors.po_approval_limit}
                                                            disabled={locked}
                                                        />
                                                    )}
                                                </Fragment>
                                            ))}
                                        </div>
                                    </div>
                                );
                            })}
                        </CardContent>
                    </Card>
                    <EnterSubmits />
                </fieldset>
            </form>

            {group && <Members {...props} group={group} locked={record.running} />}
        </RecordPage>
    );
}

/**
 * The group's PO approval limit, under the Purchase permissions. It only counts while the group gives approving, so
 * it's disabled otherwise (the value is kept).
 */
function ApprovalLimitField({
    value,
    onChange,
    approves,
    error,
    disabled,
}: {
    value: string;
    onChange: (value: string) => void;
    approves: boolean;
    error?: string;
    disabled: boolean;
}) {
    return (
        <Field data-invalid={!!error} className="mb-2 max-w-64 pl-6">
            <FieldLabel htmlFor="po_approval_limit">PO approval limit</FieldLabel>
            <MoneyInput
                id="po_approval_limit"
                value={value}
                onChange={onChange}
                placeholder="No limit"
                disabled={disabled || !approves}
                aria-invalid={!!error || undefined}
            />
            <FieldDescription>
                {approves
                    ? 'The most a member may approve one purchase order for. Empty means no limit.'
                    : 'Applies when the group can approve purchase orders.'}
            </FieldDescription>
            <FieldError>{error}</FieldError>
        </Field>
    );
}

/** Delete, in the record menu: not offered for a default group. */
function deleteItem(confirm: Confirm, url: string, group: GroupSummary): RecordMenuItem {
    return {
        key: 'delete',
        label: 'Delete',
        icon: Trash2Icon,
        variant: 'destructive',
        onSelect: confirmThenDelete(confirm, url, {
            title: `Delete ${group.fullName}?`,
            description: "Its members lose the permissions it gave them. This can't be undone.",
            confirmLabel: 'Delete',
            destructive: true,
        }),
    };
}

function Members({
    company,
    group,
    members,
    candidates,
    locked,
}: Props & {
    group: GroupSummary;
    /** While the group saves: a member change now would cancel the save's request. */
    locked: boolean;
}) {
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
        <Card className={RECORD_CARD}>
            <CardHeader className={RECORD_CARD_HEADER}>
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
                                disabled={locked}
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
                        disabled={locked}
                    />
                    <Button variant="outline" onClick={add} disabled={userId === null || processing || locked}>
                        Add member
                    </Button>
                </CardFooter>
            )}
        </Card>
    );
}
