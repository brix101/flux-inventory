import { Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';
import { toast } from 'sonner';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Checkbox } from '@/components/ui/checkbox';
import { Field, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { AppLayout } from '@/layouts/app-layout';
import type { Company, GroupSummary, Person } from '@/types';

interface UserRow extends Person {
    groups: GroupSummary[];
}

interface Invitation {
    id: number;
    email: string;
    expires_at: string;
}

interface Props {
    company: Company;
    users: UserRow[];
    groups: GroupSummary[];
    invitations: Invitation[];
    canManage: boolean;
}

export default function UsersIndex({ company, users, groups, invitations, canManage }: Props) {
    const [selected, setSelected] = useState<number[]>([]);
    const [groupId, setGroupId] = useState<string>(String(groups[0]?.id ?? ''));
    const [processing, setProcessing] = useState(false);
    const allSelected = users.length > 0 && selected.length === users.length;

    const toggle = (id: number, checked: boolean) =>
        setSelected((current) => (checked ? [...current, id] : current.filter((item) => item !== id)));

    const assign = (action: 'add' | 'remove') =>
        router.post(
            `/${company.code}/settings/group-assignments`,
            { user_ids: selected, group_id: Number(groupId), action },
            {
                preserveScroll: true,
                onStart: () => setProcessing(true),
                onFinish: () => setProcessing(false),
                onSuccess: () => setSelected([]),
                onError: (errors) => toast.error(Object.values(errors)[0]),
            },
        );

    return (
        <AppLayout title="Users">
            {canManage && (
                <Card>
                    <CardHeader>
                        <CardTitle>Invite someone</CardTitle>
                        <CardDescription>
                            People who already have an account get access right away. Others get an email link that
                            works for 7 days. Give them groups afterwards.
                        </CardDescription>
                    </CardHeader>
                    <CardContent>
                        <Form
                            action={`/${company.code}/settings/users`}
                            method="post"
                            resetOnSuccess
                            className="flex items-start gap-2"
                        >
                            {({ errors, processing }) => (
                                <>
                                    <Field data-invalid={!!errors.email} className="flex-1">
                                        <FieldLabel htmlFor="email" className="sr-only">
                                            Email
                                        </FieldLabel>
                                        <Input
                                            id="email"
                                            name="email"
                                            type="email"
                                            placeholder="name@example.com"
                                            required
                                        />
                                        <FieldError>{errors.email}</FieldError>
                                    </Field>
                                    <Button type="submit" disabled={processing}>
                                        Invite
                                    </Button>
                                </>
                            )}
                        </Form>
                    </CardContent>
                </Card>
            )}

            <Card>
                <CardHeader>
                    <CardTitle>Users of {company.name}</CardTitle>
                    <CardDescription>{users.length} people</CardDescription>
                </CardHeader>
                <CardContent className="flex flex-col gap-4">
                    {canManage && selected.length > 0 && (
                        <div className="flex flex-wrap items-center gap-2 rounded-md border bg-muted/50 p-2 text-sm">
                            <span className="px-1">{selected.length} selected</span>
                            <NativeSelect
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
                        </div>
                    )}

                    <Table>
                        <TableHeader>
                            <TableRow>
                                {canManage && (
                                    <TableHead className="w-8">
                                        <Checkbox
                                            aria-label="Select all"
                                            checked={allSelected}
                                            onCheckedChange={(checked) =>
                                                setSelected(checked ? users.map((user) => user.id) : [])
                                            }
                                        />
                                    </TableHead>
                                )}
                                <TableHead>Name</TableHead>
                                <TableHead>Groups</TableHead>
                            </TableRow>
                        </TableHeader>
                        <TableBody>
                            {users.map((user) => (
                                <TableRow key={user.id}>
                                    {canManage && (
                                        <TableCell>
                                            <Checkbox
                                                aria-label={`Select ${user.name}`}
                                                checked={selected.includes(user.id)}
                                                onCheckedChange={(checked) => toggle(user.id, checked)}
                                            />
                                        </TableCell>
                                    )}
                                    <TableCell>
                                        <Link
                                            href={`/${company.code}/settings/users/${user.id}`}
                                            className="grid leading-tight hover:underline"
                                        >
                                            <span className="font-medium">{user.name}</span>
                                            <span className="text-muted-foreground">{user.email}</span>
                                        </Link>
                                    </TableCell>
                                    <TableCell>
                                        <div className="flex flex-wrap gap-1">
                                            {user.groups.length === 0 && (
                                                <span className="text-muted-foreground">No groups</span>
                                            )}
                                            {user.groups.map((group) => (
                                                <Badge key={group.id} variant="secondary">
                                                    {group.fullName}
                                                </Badge>
                                            ))}
                                        </div>
                                    </TableCell>
                                </TableRow>
                            ))}
                        </TableBody>
                    </Table>
                </CardContent>
            </Card>

            {invitations.length > 0 && (
                <Card>
                    <CardHeader>
                        <CardTitle>Pending invitations</CardTitle>
                    </CardHeader>
                    <CardContent className="flex flex-col gap-2 text-sm">
                        {invitations.map((invitation) => (
                            <div key={invitation.id} className="flex justify-between">
                                <span>{invitation.email}</span>
                                <span className="text-muted-foreground">
                                    Expires {new Date(invitation.expires_at).toLocaleDateString()}
                                </span>
                            </div>
                        ))}
                    </CardContent>
                </Card>
            )}
        </AppLayout>
    );
}
