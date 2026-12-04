import { Form } from '@inertiajs/react';

import { Avatar, AvatarFallback } from '@/components/ui/avatar';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Field, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { AppLayout } from '@/layouts/app-layout';
import type { Company, SharedUser } from '@/types';

interface Invitation {
    id: number;
    email: string;
    expires_at: string;
}

interface Props {
    company: Company;
    members: SharedUser[];
    invitations: Invitation[];
    canManage: boolean;
}

export default function Members({ company, members, invitations, canManage }: Props) {
    return (
        <AppLayout title="Members">
            {canManage && (
                <Card>
                    <CardHeader>
                        <CardTitle>Invite someone</CardTitle>
                        <CardDescription>
                            People who already have an account get access right away. Others get an email link that
                            works for 7 days.
                        </CardDescription>
                    </CardHeader>
                    <CardContent>
                        <Form
                            action={`/${company.code}/settings/members`}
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
                    <CardTitle>Members of {company.name}</CardTitle>
                    <CardDescription>{members.length} people</CardDescription>
                </CardHeader>
                <CardContent className="flex flex-col gap-4">
                    {members.map((member) => (
                        <div key={member.id} className="flex items-center gap-3">
                            <Avatar className="size-8">
                                <AvatarFallback>{member.name.slice(0, 2).toUpperCase()}</AvatarFallback>
                            </Avatar>
                            <div className="grid text-sm leading-tight">
                                <span className="font-medium">{member.name}</span>
                                <span className="text-muted-foreground">{member.email}</span>
                            </div>
                        </div>
                    ))}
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
