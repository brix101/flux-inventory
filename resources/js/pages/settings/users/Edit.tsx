import { router } from '@inertiajs/react';
import { useState } from 'react';
import { toast } from 'sonner';

import { HistoryPanel } from '@/components/history-panel';
import { RecordHeader } from '@/components/record/record-header';
import { RECORD_CARD, RECORD_CARD_HEADER, RecordPage } from '@/components/record/record-page';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from '@/components/ui/card';
import { Checkbox } from '@/components/ui/checkbox';
import { Field, FieldLabel } from '@/components/ui/field';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { useUnsavedChanges } from '@/hooks/use-unsaved-changes';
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

/** Permissions an override may deny but not grant: approving purchase orders comes with a group's limit. */
const GROUP_ONLY = new Set(['purchase-orders:approve']);

const appLabel = (apps: AppOption[], key: string) =>
    apps.find((app) => app.key === key)?.label ?? (key === 'general' ? 'General' : key);

export default function UsersEdit(props: Props) {
    const { company, member, canManage } = props;
    // Both forms live here, so switching tabs keeps what was changed and leaving warns about either.
    const access = useAccessRights(props);
    const overrides = useOverrides(props);
    useUnsavedChanges(access.isDirty || overrides.isDirty);

    return (
        <AppLayout title={member.name} breadcrumbs={[{ label: member.name }]}>
            <RecordPage
                header={<RecordHeader title={member.name} description={member.email} />}
                aside={<HistoryPanel history={props.history} timeZone={company.timezone} />}
            >
                <Tabs defaultValue="access">
                    <TabsList variant="line">
                        <TabsTrigger value="access">Access rights</TabsTrigger>
                        <TabsTrigger value="overrides">Overrides</TabsTrigger>
                        <TabsTrigger value="effective">Effective permissions</TabsTrigger>
                    </TabsList>
                    <TabsContent value="access">
                        <AccessRights {...props} form={access} readOnly={!canManage} />
                    </TabsContent>
                    <TabsContent value="overrides">
                        <Overrides {...props} form={overrides} readOnly={!canManage} />
                    </TabsContent>
                    <TabsContent value="effective">
                        <EffectivePermissions {...props} />
                    </TabsContent>
                </Tabs>
            </RecordPage>
        </AppLayout>
    );
}

/** The person's level per app and their other groups, as the page loaded them. */
function savedAccess({ groups, memberGroupIds, apps }: Props) {
    // Like Odoo: one level per app. If somehow in several, show the highest.
    const levels: Record<string, string> = Object.fromEntries(
        apps.map((app) => {
            const chosen = groups
                .filter((group) => group.app === app.key && memberGroupIds.includes(group.id))
                .sort((a, b) => a.level - b.level);
            return [app.key, String(chosen.at(-1)?.id ?? '')];
        }),
    );
    const others = groups
        .filter((group) => group.app === null && memberGroupIds.includes(group.id))
        .map((group) => group.id);

    return { levels, others };
}

function useAccessRights(props: Props) {
    const saved = savedAccess(props);
    const [levels, setLevels] = useState(saved.levels);
    const [others, setOthers] = useState(saved.others);
    const [processing, setProcessing] = useState(false);
    const isDirty =
        Object.keys(saved.levels).some((app) => levels[app] !== saved.levels[app]) ||
        others.length !== saved.others.length ||
        others.some((id) => !saved.others.includes(id));

    const save = () => {
        const groupIds = [...Object.values(levels).filter(Boolean).map(Number), ...others];
        router.put(
            `/${props.company.code}/settings/users/${props.member.id}/groups`,
            { group_ids: groupIds },
            {
                preserveScroll: true,
                onStart: () => setProcessing(true),
                onFinish: () => setProcessing(false),
                onError: (errors) => toast.error(Object.values(errors)[0]),
            },
        );
    };

    return { levels, setLevels, others, setOthers, processing, isDirty, save };
}

function savedOverrides({ effective }: Props): Record<string, OverrideChoice> {
    return Object.fromEntries(
        effective.map((row) => [row.name, row.override === null ? 'inherit' : row.override ? 'grant' : 'deny']),
    );
}

function useOverrides(props: Props) {
    const saved = savedOverrides(props);
    const [choices, setChoices] = useState(saved);
    const [processing, setProcessing] = useState(false);
    const isDirty = Object.entries(choices).some(([name, choice]) => saved[name] !== choice);

    const save = () => {
        const pick = (choice: OverrideChoice) =>
            Object.entries(choices)
                .filter(([, value]) => value === choice)
                .map(([name]) => name);
        router.put(
            `/${props.company.code}/settings/users/${props.member.id}/overrides`,
            { granted: pick('grant'), denied: pick('deny') },
            {
                preserveScroll: true,
                onStart: () => setProcessing(true),
                onFinish: () => setProcessing(false),
                onError: (errors) => toast.error(Object.values(errors)[0]),
            },
        );
    };

    return { choices, setChoices, processing, isDirty, save };
}

function AccessRights({
    groups,
    apps,
    form,
    readOnly,
}: Props & { form: ReturnType<typeof useAccessRights>; readOnly: boolean }) {
    const appGroups = (app: string) => groups.filter((group) => group.app === app).sort((a, b) => a.level - b.level);
    const otherGroups = groups.filter((group) => group.app === null);
    const { levels, setLevels, others, setOthers } = form;

    return (
        <Card className={RECORD_CARD}>
            <CardHeader className={RECORD_CARD_HEADER}>
                <CardTitle>Access rights</CardTitle>
                <CardDescription>
                    Pick a level for each app. A higher level includes everything the lower ones give.
                </CardDescription>
            </CardHeader>
            <CardContent className="grid gap-6 xl:grid-cols-2">
                <div className="flex flex-col gap-4">
                    {apps.map((app) => (
                        <Field key={app.key} orientation="horizontal" className="justify-between">
                            <FieldLabel htmlFor={`app-${app.key}`}>{app.label}</FieldLabel>
                            <NativeSelect
                                id={`app-${app.key}`}
                                className="w-48"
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
                    <Button onClick={form.save} disabled={form.processing}>
                        Save access rights
                    </Button>
                </CardFooter>
            )}
        </Card>
    );
}

function Overrides({
    company,
    member,
    permissions,
    effective,
    apps,
    form,
    readOnly,
}: Props & { form: ReturnType<typeof useOverrides>; readOnly: boolean }) {
    const { choices, setChoices } = form;
    const fromGroups = new Set(effective.filter((row) => row.groups.length > 0).map((row) => row.name));

    return (
        <Card className={RECORD_CARD}>
            <CardHeader className={RECORD_CARD_HEADER}>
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
                            {/* Approving comes from a group, with its limit: the server refuses this grant. */}
                            <NativeSelectOption
                                value="grant"
                                disabled={GROUP_ONLY.has(permission.name) && choices[permission.name] !== 'grant'}
                            >
                                {GROUP_ONLY.has(permission.name) ? 'Grant (through a group only)' : 'Grant'}
                            </NativeSelectOption>
                            <NativeSelectOption value="deny">Deny</NativeSelectOption>
                        </NativeSelect>
                    )}
                />
            </CardContent>
            {!readOnly && (
                <CardFooter>
                    <Button onClick={form.save} disabled={form.processing}>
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
        <Card className={RECORD_CARD}>
            <CardHeader className={RECORD_CARD_HEADER}>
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
