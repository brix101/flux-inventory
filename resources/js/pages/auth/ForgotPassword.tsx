import { Form, Link } from '@inertiajs/react';

import { Button } from '@/components/ui/button';
import { Field, FieldError, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { AuthLayout } from '@/layouts/auth-layout';

export default function ForgotPassword() {
    return (
        <AuthLayout title="Forgot password" description="We'll email you a link to set a new password">
            <Form action="/forgot-password" method="post">
                {({ errors, processing }) => (
                    <FieldGroup>
                        <Field data-invalid={!!errors.email}>
                            <FieldLabel htmlFor="email">Email</FieldLabel>
                            <Input id="email" name="email" type="email" autoComplete="username" required autoFocus />
                            <FieldError>{errors.email}</FieldError>
                        </Field>
                        <Button type="submit" disabled={processing} className="w-full">
                            Email reset link
                        </Button>
                        <Link href="/login" className="text-center text-sm underline-offset-4 hover:underline">
                            Back to log in
                        </Link>
                    </FieldGroup>
                )}
            </Form>
        </AuthLayout>
    );
}
