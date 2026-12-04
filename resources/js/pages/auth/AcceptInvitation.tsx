import { Form, usePage } from '@inertiajs/react';

import { Button } from '@/components/ui/button';
import { Field, FieldError, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { AuthLayout } from '@/layouts/auth-layout';

interface Props {
    email: string;
    companyName: string;
    hasAccount: boolean;
}

export default function AcceptInvitation({ email, companyName, hasAccount }: Props) {
    const { url } = usePage();

    return (
        <AuthLayout
            title={`Join ${companyName}`}
            description={hasAccount ? `${email} already has an account` : 'Set up your account to get started'}
        >
            <Form action={url} method="post" resetOnError={['password', 'password_confirmation']}>
                {({ errors, processing }) => (
                    <FieldGroup>
                        {!hasAccount && (
                            <>
                                <Field>
                                    <FieldLabel htmlFor="email">Email</FieldLabel>
                                    <Input id="email" type="email" autoComplete="username" value={email} readOnly />
                                </Field>
                                <Field data-invalid={!!errors.name}>
                                    <FieldLabel htmlFor="name">Name</FieldLabel>
                                    <Input id="name" name="name" autoComplete="name" required autoFocus />
                                    <FieldError>{errors.name}</FieldError>
                                </Field>
                                <Field data-invalid={!!errors.password}>
                                    <FieldLabel htmlFor="password">Password</FieldLabel>
                                    <Input
                                        id="password"
                                        name="password"
                                        type="password"
                                        autoComplete="new-password"
                                        required
                                    />
                                    <FieldError>{errors.password}</FieldError>
                                </Field>
                                <Field>
                                    <FieldLabel htmlFor="password_confirmation">Confirm password</FieldLabel>
                                    <Input
                                        id="password_confirmation"
                                        name="password_confirmation"
                                        type="password"
                                        autoComplete="new-password"
                                        required
                                    />
                                </Field>
                            </>
                        )}
                        <Button type="submit" disabled={processing} className="w-full">
                            {hasAccount ? 'Accept invitation' : 'Create account'}
                        </Button>
                    </FieldGroup>
                )}
            </Form>
        </AuthLayout>
    );
}
