import { Form, router, usePage } from '@inertiajs/react';
import { MailIcon, PlusIcon, UsersIcon } from 'lucide-react';
import { useCallback, useEffect, useState } from 'react';
import { toast } from 'sonner';

import { useConfirm } from '@/components/confirm-dialog';
import { EmptyState } from '@/components/empty-state';
import { BulkBar } from '@/components/list/bulk-bar';
import { DataTable } from '@/components/list/data-table';
import { ExportButton } from '@/components/list/export-button';
import { ListPage } from '@/components/list/list-page';
import { ListToolbar } from '@/components/list/list-toolbar';
import { PageNumbers } from '@/components/list/pagination';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card';
import {
    Dialog,
    DialogContent,
    DialogDescription,
    DialogFooter,
    DialogHeader,
    DialogTitle,
    DialogTrigger,
} from '@/components/ui/dialog';
import { Field, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { nextSort, visitList } from '@/lib/list-query';
import { hasQueryFlag, withoutQueryParam } from '@/lib/query-flag';
import type { Company, GroupSummary, Person } from '@/types';
import type { Column, FilterDefinition, ListQuery, NumberedPage } from '@/types/list';

interface UserRow extends Person {
    groups: GroupSummary[];
}

interface Invitation {
    id: number;
    email: string;
    expires_at: string;
}

type Filters = {
    search: string | null;
    group: number | null;
    sort: string | null;
    per_page: number | null;
};

interface Props {
    company: Company;
    users: NumberedPage<UserRow>;
    filters: Filters;
    groups: GroupSummary[];
    invitations: Invitation[];
    canManage: boolean;
}

const columns: Column<UserRow>[] = [
    {
        key: 'name',
        label: 'Name',
        sort: 'name',
        cell: (user) => (
            <span className="grid leading-tight">
                <span className="font-medium">{user.name}</span>
                <span className="text-muted-foreground">{user.email}</span>
            </span>
        ),
    },
    {
        key: 'groups',
        label: 'Groups',
        cell: (user) => (
            <div className="flex flex-wrap gap-1">
                {user.groups.length === 0 && <span className="text-muted-foreground">No groups</span>}
                {user.groups.map((group) => (
                    <Badge key={group.id} variant="secondary">
                        {group.fullName}
                    </Badge>
                ))}
            </div>
        ),
    },
];

export default function UsersIndex({ company, users, filters, groups, invitations, canManage }: Props) {
    const path = `/${company.code}/settings/users`;
    const change = useCallback(
        (changes: ListQuery) => visitList(path, { ...filters, page: users.current_page }, changes),
        [path, filters, users.current_page],
    );
    const [checked, setSelected] = useState<number[]>([]);
    // Selection covers the current page only; ids from another page or filter don't count.
    const selected = checked.filter((id) => users.data.some((user) => user.id === id));
    const filterDefinitions: FilterDefinition[] = [
        {
            type: 'select',
            key: 'group',
            label: 'Group',
            options: groups.map((group) => ({ value: String(group.id), label: group.fullName })),
        },
    ];
    const filtering = Boolean(filters.search || filters.group);

    return (
        <ListPage
            title="Users"
            description={`People with access to ${company.name}.`}
            action={
                <>
                    <ExportButton path={path} filters={filters} />
                    {canManage && <InviteDialog company={company} />}
                </>
            }
        >
            <ListToolbar
                query={filters}
                onChange={change}
                filters={filterDefinitions}
                searchPlaceholder="Search name or email"
            />

            {canManage && (
                <BulkBar count={selected.length} onClear={() => setSelected([])}>
                    <BulkGroupActions
                        company={company}
                        groups={groups}
                        selected={selected}
                        onDone={() => setSelected([])}
                    />
                </BulkBar>
            )}

            <DataTable
                name="users"
                rows={users.data}
                columns={columns}
                href={(user) => `${path}/${user.id}`}
                sort={filters.sort ?? 'name'}
                onSort={(column) => change({ sort: nextSort(filters.sort ?? 'name', column) })}
                selected={canManage ? selected : undefined}
                onSelectedChange={canManage ? setSelected : undefined}
                rowLabel={(user) => user.name}
                empty={
                    <EmptyState
                        icon={UsersIcon}
                        title={filtering ? 'Nobody matches these filters' : 'No users yet'}
                        description={filtering ? 'Try another search or remove a filter.' : undefined}
                        action={
                            filtering && (
                                <Button variant="outline" onClick={() => change({ search: null, group: null })}>
                                    Clear filters
                                </Button>
                            )
                        }
                    />
                }
            />

            <PageNumbers page={users} onPerPage={(perPage) => change({ per_page: perPage })} />

            {invitations.length > 0 && (
                <Card size="sm" className="max-w-xl">
                    <CardHeader>
                        <CardTitle>Pending invitations</CardTitle>
                    </CardHeader>
                    <CardContent className="flex flex-col gap-2 text-sm">
                        {invitations.map((invitation) => (
                            <div key={invitation.id} className="flex items-center justify-between gap-4">
                                <span className="flex items-center gap-2">
                                    <MailIcon className="size-4 text-muted-foreground" />
                                    {invitation.email}
                                </span>
                                <span className="text-muted-foreground">
                                    Expires{' '}
                                    {new Date(invitation.expires_at).toLocaleDateString(undefined, {
                                        timeZone: company.timezone,
                                    })}
                                </span>
                            </div>
                        ))}
                    </CardContent>
                </Card>
            )}
        </ListPage>
    );
}

/**
 * The Invite dialog. `?invite=1` (the sidebar's "+") opens it on arrival and is dropped from the URL at once, so a
 * reload or the redirect back after sending doesn't open it again.
 */
function InviteDialog({ company }: { company: Company }) {
    const { url } = usePage();
    const asked = hasQueryFlag(url, 'invite');
    const [open, setOpen] = useState(asked);
    const [wasAsked, setWasAsked] = useState(asked);
    // The flag leaves the URL right away, so clicking the "+" again while on this page sets it anew: open again.
    if (asked !== wasAsked) {
        setWasAsked(asked);
        if (asked) {
            setOpen(true);
        }
    }
    useEffect(() => {
        if (asked) {
            router.replace({ url: withoutQueryParam(url, 'invite'), preserveState: true, preserveScroll: true });
        }
    }, [asked, url]);

    return (
        <Dialog open={open} onOpenChange={setOpen}>
            <DialogTrigger render={<Button />}>
                <PlusIcon />
                Invite
            </DialogTrigger>
            <DialogContent>
                <DialogHeader>
                    <DialogTitle>Invite someone</DialogTitle>
                    <DialogDescription>
                        They get an email link that works for 7 days and accept it with their own account. Give them
                        groups afterwards.
                    </DialogDescription>
                </DialogHeader>
                <Form
                    action={`/${company.code}/settings/users`}
                    method="post"
                    resetOnSuccess
                    options={{ preserveScroll: true }}
                    onSuccess={() => setOpen(false)}
                    className="grid gap-4"
                >
                    {({ errors, processing }) => (
                        <>
                            <Field data-invalid={!!errors.email}>
                                <FieldLabel htmlFor="invite-email">Email</FieldLabel>
                                <Input
                                    id="invite-email"
                                    name="email"
                                    type="email"
                                    placeholder="name@example.com"
                                    autoFocus
                                    required
                                    aria-invalid={!!errors.email}
                                />
                                <FieldError>{errors.email}</FieldError>
                            </Field>
                            <DialogFooter>
                                <Button type="button" variant="outline" onClick={() => setOpen(false)}>
                                    Cancel
                                </Button>
                                <Button type="submit" disabled={processing}>
                                    Send invitation
                                </Button>
                            </DialogFooter>
                        </>
                    )}
                </Form>
            </DialogContent>
        </Dialog>
    );
}

function BulkGroupActions({
    company,
    groups,
    selected,
    onDone,
}: {
    company: Company;
    groups: GroupSummary[];
    selected: number[];
    onDone: () => void;
}) {
    const confirm = useConfirm();
    const [groupId, setGroupId] = useState<string>(String(groups[0]?.id ?? ''));
    const [processing, setProcessing] = useState(false);
    const groupName = groups.find((group) => String(group.id) === groupId)?.fullName ?? '';

    const assign = async (action: 'add' | 'remove') => {
        if (
            action === 'remove' &&
            !(await confirm({
                title: `Remove ${selected.length} ${selected.length === 1 ? 'person' : 'people'} from ${groupName}?`,
                description: 'They lose what this group gives them right away.',
                confirmLabel: 'Remove',
                destructive: true,
            }))
        ) {
            return;
        }

        router.post(
            `/${company.code}/settings/group-assignments`,
            { user_ids: selected, group_id: Number(groupId), action },
            {
                preserveScroll: true,
                preserveState: true,
                onStart: () => setProcessing(true),
                onFinish: () => setProcessing(false),
                onSuccess: onDone,
                onError: (errors) => toast.error(Object.values(errors)[0]),
            },
        );
    };

    return (
        <>
            <NativeSelect
                size="sm"
                aria-label="Group"
                value={groupId}
                onChange={(event) => setGroupId(event.target.value)}
            >
                {groups.map((group) => (
                    <NativeSelectOption key={group.id} value={group.id}>
                        {group.fullName}
                    </NativeSelectOption>
                ))}
            </NativeSelect>
            <Button size="sm" disabled={processing} onClick={() => assign('add')}>
                Add to group
            </Button>
            <Button size="sm" variant="outline" disabled={processing} onClick={() => assign('remove')}>
                Remove from group
            </Button>
        </>
    );
}
