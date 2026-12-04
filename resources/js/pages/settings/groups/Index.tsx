import { Link } from '@inertiajs/react';
import { PlusIcon } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { AppLayout } from '@/layouts/app-layout';
import type { Company, GroupSummary } from '@/types';

interface GroupRow extends GroupSummary {
    memberCount: number;
    permissionCount: number;
}

interface Props {
    company: Company;
    groups: GroupRow[];
}

export default function GroupsIndex({ company, groups }: Props) {
    return (
        <AppLayout title="Groups">
            <Card>
                <CardHeader className="flex flex-row items-start justify-between gap-4">
                    <div className="grid gap-1.5">
                        <CardTitle>Groups of {company.name}</CardTitle>
                        <CardDescription>
                            A person can be in any number of groups. They get every permission their groups give.
                        </CardDescription>
                    </div>
                    <Button render={<Link href={`/${company.code}/settings/groups/create`} />}>
                        <PlusIcon />
                        New group
                    </Button>
                </CardHeader>
                <CardContent>
                    <Table>
                        <TableHeader>
                            <TableRow>
                                <TableHead>Group</TableHead>
                                <TableHead className="text-right">Members</TableHead>
                                <TableHead className="text-right">Permissions</TableHead>
                            </TableRow>
                        </TableHeader>
                        <TableBody>
                            {groups.map((group) => (
                                <TableRow key={group.id}>
                                    <TableCell>
                                        <Link
                                            href={`/${company.code}/settings/groups/${group.id}`}
                                            className="font-medium hover:underline"
                                        >
                                            {group.fullName}
                                        </Link>
                                        {group.isDefault && (
                                            <Badge variant="outline" className="ml-2">
                                                Default
                                            </Badge>
                                        )}
                                    </TableCell>
                                    <TableCell className="text-right">{group.memberCount}</TableCell>
                                    <TableCell className="text-right">{group.permissionCount}</TableCell>
                                </TableRow>
                            ))}
                        </TableBody>
                    </Table>
                </CardContent>
            </Card>
        </AppLayout>
    );
}
