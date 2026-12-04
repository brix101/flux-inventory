import { Form, Link, router, usePage } from '@inertiajs/react';

import { Button } from '@/components/ui/button';
import { Field, FieldError, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { PasswordInput } from '@/components/password-input';
import { AuthLayout } from '@/layouts/auth-layout';

type AcceptState = 'new' | 'log_in' | 'accept' | 'wrong_account';

interface Props {
    email: string;
    companyName: string;
    hasAccount: boolean;
    state: AcceptState;
    loginUrl: string | null;
}

export default function AcceptInvitation({ email, companyName, hasAccount, state, loginUrl }: Props) {
    const { url } = usePage();
    const title = `Join ${companyName}`;

    if (state === 'log_in') {
        return (
            <AuthLayout title={title} description={`Log in as ${email} to accept this invitation.`}>
                <Button className="w-full" render={<Link href={loginUrl ?? '/login'} />}>
                    Log in to accept
                </Button>
            </AuthLayout>
        );
    }

    if (state === 'wrong_account') {
        return <WrongAccount title={title} email={email} hasAccount={hasAccount} />;
    }

    if (state === 'accept') {
        return (
            <AuthLayout title={title} description={`Accept to add ${companyName} to your companies.`}>
                <Form action={url} method="post">
                    {({ processing }) => <SubmitButton processing={processing}>Accept invitation</SubmitButton>}
                </Form>
            </AuthLayout>
        );
    }

    return (
        <AuthLayout title={title} description="Set up your account to get started">
            <Form action={url} method="post" resetOnError={['password', 'password_confirmation']}>
                {({ errors, processing }) => (
                    <FieldGroup>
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
                            <PasswordInput id="password" name="password" autoComplete="new-password" required />
                            <FieldError>{errors.password}</FieldError>
                        </Field>
                        <Field>
                            <FieldLabel htmlFor="password_confirmation">Confirm password</FieldLabel>
                            <PasswordInput
                                id="password_confirmation"
                                name="password_confirmation"
                                autoComplete="new-password"
                                required
                            />
                        </Field>
                        <SubmitButton processing={processing}>Create account</SubmitButton>
                    </FieldGroup>
                )}
            </Form>
        </AuthLayout>
    );
}

function SubmitButton({ processing, children }: { processing: boolean; children: React.ReactNode }) {
    return (
        <Button type="submit" disabled={processing} className="w-full">
            {children}
        </Button>
    );
}

function WrongAccount({ title, email, hasAccount }: { title: string; email: string; hasAccount: boolean }) {
    const { url } = usePage();

    // Logging out brings the visitor back here, where the page offers to log in or set up the account.
    const logOut = () => router.post('/logout', {}, { onSuccess: () => router.visit(url) });

    return (
        <AuthLayout
            title={title}
            description={
                hasAccount
                    ? `This invitation is for ${email}. Log out and log in as that account to accept.`
                    : `This invitation is for ${email}. Log out to set up that account.`
            }
        >
            <Button className="w-full" variant="outline" onClick={logOut}>
                Log out
            </Button>
        </AuthLayout>
    );
}
