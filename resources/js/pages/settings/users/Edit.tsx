import { Link, router } from '@inertiajs/react';
import { ArrowLeftIcon } from 'lucide-react';
import { useState } from 'react';
import { toast } from 'sonner';

import { HistoryPanel } from '@/components/history-panel';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from '@/components/ui/card';
import { Checkbox } from '@/components/ui/checkbox';
import { Field, FieldLabel } from '@/components/ui/field';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { AppLayout } from '@/layouts/app-layout';
import type { AppOption, Company, GroupSummary, HistoryEntry, PermissionOption, Person } from '@/types';

interface Effective {
    name: string;
    allowed: boolean;
    groups: string[];
    override: boolean | null;
}

interface Props {
    company: Company;
    member: Person;
    groups: GroupSummary[];
    memberGroupIds: number[];
    apps: AppOption[];
    permissions: PermissionOption[];
    effective: Effective[];
    canManage: boolean;
    history?: HistoryEntry[];
}

type OverrideChoice = 'inherit' | 'grant' | 'deny';

const appLabel = (apps: AppOption[], key: string) =>
    apps.find((app) => app.key === key)?.label ?? (key === 'general' ? 'General' : key);

export default function UsersEdit(props: Props) {
    const { company, member, canManage } = props;

    return (
        <AppLayout title={member.name}>
            <div className="flex items-center gap-3">
                <Button
                    variant="ghost"
                    size="icon"
                    render={<Link href={`/${company.code}/settings/users`} />}
                    aria-label="Back to users"
                >
                    <ArrowLeftIcon />
                </Button>
                <div className="grid leading-tight">
                    <span className="font-medium">{member.name}</span>
                    <span className="text-sm text-muted-foreground">{member.email}</span>
                </div>
            </div>

            <Tabs defaultValue="access">
                <TabsList>
                    <TabsTrigger value="access">Access rights</TabsTrigger>
                    <TabsTrigger value="overrides">Overrides</TabsTrigger>
                    <TabsTrigger value="effective">Effective permissions</TabsTrigger>
                </TabsList>
                <TabsContent value="access">
                    <AccessRights {...props} readOnly={!canManage} />
                </TabsContent>
                <TabsContent value="overrides">
                    <Overrides {...props} readOnly={!canManage} />
                </TabsContent>
                <TabsContent value="effective">
                    <EffectivePermissions {...props} />
                </TabsContent>
            </Tabs>

            <HistoryPanel history={props.history} timeZone={company.timezone} />
        </AppLayout>
    );
}

function AccessRights({ company, member, groups, memberGroupIds, apps, readOnly }: Props & { readOnly: boolean }) {
    const appGroups = (app: string) => groups.filter((group) => group.app === app).sort((a, b) => a.level - b.level);
    const otherGroups = groups.filter((group) => group.app === null);

    // Like Odoo: one level per app. If somehow in several, show the highest.
    const [levels, setLevels] = useState<Record<string, string>>(() =>
        Object.fromEntries(
            apps.map((app) => {
                const chosen = appGroups(app.key).filter((group) => memberGroupIds.includes(group.id));
                return [app.key, String(chosen.at(-1)?.id ?? '')];
            }),
        ),
    );
    const [others, setOthers] = useState<number[]>(() =>
        otherGroups.filter((group) => memberGroupIds.includes(group.id)).map((group) => group.id),
    );
    const [processing, setProcessing] = useState(false);

    const save = () => {
        const groupIds = [...Object.values(levels).filter(Boolean).map(Number), ...others];
        router.put(
            `/${company.code}/settings/users/${member.id}/groups`,
            { group_ids: groupIds },
            {
                preserveScroll: true,
                onStart: () => setProcessing(true),
                onFinish: () => setProcessing(false),
                onError: (errors) => toast.error(Object.values(errors)[0]),
            },
        );
    };

    return (
        <Card>
            <CardHeader>
                <CardTitle>Access rights</CardTitle>
                <CardDescription>
                    Pick a level for each app. A higher level includes everything the lower ones give.
                </CardDescription>
            </CardHeader>
            <CardContent className="grid gap-6 md:grid-cols-2">
                <div className="flex flex-col gap-4">
                    {apps.map((app) => (
                        <Field key={app.key} orientation="horizontal" className="justify-between">
                            <FieldLabel htmlFor={`app-${app.key}`}>{app.label}</FieldLabel>
                            <NativeSelect
                                id={`app-${app.key}`}
                                value={levels[app.key]}
                                disabled={readOnly}
                                onChange={(event) =>
                                    setLevels((current) => ({ ...current, [app.key]: event.target.value }))
                                }
                            >
                                <NativeSelectOption value="">None</NativeSelectOption>
                                {appGroups(app.key).map((group) => (
                                    <NativeSelectOption key={group.id} value={group.id}>
                                        {group.name}
                                    </NativeSelectOption>
                                ))}
                            </NativeSelect>
                        </Field>
                    ))}
                </div>
                <div className="flex flex-col gap-3">
                    <span className="text-sm font-medium">Other groups</span>
                    {otherGroups.map((group) => (
                        <Field key={group.id} orientation="horizontal">
                            <Checkbox
                                id={`group-${group.id}`}
                                checked={others.includes(group.id)}
                                disabled={readOnly}
                                onCheckedChange={(checked) =>
                                    setOthers((current) =>
                                        checked ? [...current, group.id] : current.filter((id) => id !== group.id),
                                    )
                                }
                            />
                            <FieldLabel htmlFor={`group-${group.id}`}>{group.name}</FieldLabel>
                        </Field>
                    ))}
                </div>
            </CardContent>
            {!readOnly && (
                <CardFooter>
                    <Button onClick={save} disabled={processing}>
                        Save access rights
                    </Button>
                </CardFooter>
            )}
        </Card>
    );
}

function Overrides({ company, member, permissions, effective, apps, readOnly }: Props & { readOnly: boolean }) {
    const [choices, setChoices] = useState<Record<string, OverrideChoice>>(() =>
        Object.fromEntries(
            effective.map((row) => [row.name, row.override === null ? 'inherit' : row.override ? 'grant' : 'deny']),
        ),
    );
    const [processing, setProcessing] = useState(false);
    const fromGroups = new Set(effective.filter((row) => row.groups.length > 0).map((row) => row.name));

    const save = () => {
        const pick = (choice: OverrideChoice) =>
            Object.entries(choices)
                .filter(([, value]) => value === choice)
                .map(([name]) => name);
        router.put(
            `/${company.code}/settings/users/${member.id}/overrides`,
            { granted: pick('grant'), denied: pick('deny') },
            {
                preserveScroll: true,
                onStart: () => setProcessing(true),
                onFinish: () => setProcessing(false),
                onError: (errors) => toast.error(Object.values(errors)[0]),
            },
        );
    };

    return (
        <Card>
            <CardHeader>
                <CardTitle>Overrides</CardTitle>
                <CardDescription>
                    Grant or deny single permissions for {member.name} in {company.name}, on top of their groups.
                </CardDescription>
            </CardHeader>
            <CardContent>
                <PermissionTable
                    apps={apps}
                    permissions={permissions}
                    header="Override"
                    cell={(permission) => (
                        <NativeSelect
                            size="sm"
                            aria-label={`Override for ${permission.label}`}
                            value={choices[permission.name]}
                            disabled={readOnly}
                            onChange={(event) =>
                                setChoices((current) => ({
                                    ...current,
                                    [permission.name]: event.target.value as OverrideChoice,
                                }))
                            }
                        >
                            <NativeSelectOption value="inherit">
                                From groups ({fromGroups.has(permission.name) ? 'yes' : 'no'})
                            </NativeSelectOption>
                            <NativeSelectOption value="grant">Grant</NativeSelectOption>
                            <NativeSelectOption value="deny">Deny</NativeSelectOption>
                        </NativeSelect>
                    )}
                />
            </CardContent>
            {!readOnly && (
                <CardFooter>
                    <Button onClick={save} disabled={processing}>
                        Save overrides
                    </Button>
                </CardFooter>
            )}
        </Card>
    );
}

function EffectivePermissions({ permissions, effective, apps }: Props) {
    const byName = Object.fromEntries(effective.map((row) => [row.name, row]));

    return (
        <Card>
            <CardHeader>
                <CardTitle>Effective permissions</CardTitle>
                <CardDescription>What this person can do now, and which group or override gives it.</CardDescription>
            </CardHeader>
            <CardContent>
                <PermissionTable
                    apps={apps}
                    permissions={permissions}
                    header="Source"
                    cell={(permission) => {
                        const row = byName[permission.name];
                        if (row.override !== null) {
                            return (
                                <Badge variant={row.override ? 'default' : 'destructive'}>
                                    {row.override ? 'Granted by override' : 'Denied by override'}
                                </Badge>
                            );
                        }
                        if (row.allowed) {
                            return <span className="text-sm">{row.groups.join(', ')}</span>;
                        }
                        return <span className="text-sm text-muted-foreground">Not allowed</span>;
                    }}
                />
            </CardContent>
        </Card>
    );
}

function PermissionTable({
    apps,
    permissions,
    header,
    cell,
}: {
    apps: AppOption[];
    permissions: PermissionOption[];
    header: string;
    cell: (permission: PermissionOption) => React.ReactNode;
}) {
    const appKeys = [...new Set(permissions.map((permission) => permission.app))];

    return (
        <Table>
            <TableHeader>
                <TableRow>
                    <TableHead>Permission</TableHead>
                    <TableHead>{header}</TableHead>
                </TableRow>
            </TableHeader>
            <TableBody>
                {appKeys.map((app) => (
                    <AppRows key={app} label={appLabel(apps, app)}>
                        {permissions
                            .filter((permission) => permission.app === app)
                            .map((permission) => (
                                <TableRow key={permission.name}>
                                    <TableCell>
                                        <div className="grid leading-tight">
                                            <span>{permission.label}</span>
                                            <code className="text-xs text-muted-foreground">{permission.name}</code>
                                        </div>
                                    </TableCell>
                                    <TableCell>{cell(permission)}</TableCell>
                                </TableRow>
                            ))}
                    </AppRows>
                ))}
            </TableBody>
        </Table>
    );
}

function AppRows({ label, children }: { label: string; children: React.ReactNode }) {
    return (
        <>
            <TableRow className="bg-muted/50 hover:bg-muted/50">
                <TableCell colSpan={2} className="font-medium">
                    {label}
                </TableCell>
            </TableRow>
            {children}
        </>
    );
}
