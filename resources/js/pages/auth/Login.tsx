import { Form, Link } from '@inertiajs/react';

import { Field, FieldError, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { PasswordInput } from '@/components/password-input';
import { SubmitButton } from '@/components/submit-button';
import { AuthLayout } from '@/layouts/auth-layout';

export default function Login() {
    return (
        <AuthLayout title="Log in" description="Use your work email and password">
            <Form action="/login" method="post" resetOnError={['password']}>
                {({ errors, processing }) => (
                    <FieldGroup>
                        <Field data-invalid={!!errors.email}>
                            <FieldLabel htmlFor="email">Email</FieldLabel>
                            <Input id="email" name="email" type="email" autoComplete="username" required autoFocus />
                            <FieldError>{errors.email}</FieldError>
                        </Field>
                        {/* The link follows the input in the DOM so Tab goes from email to password; the grid puts it beside the label. */}
                        <Field
                            data-invalid={!!errors.password}
                            className="grid grid-cols-[1fr_auto] items-baseline gap-x-4"
                        >
                            <FieldLabel htmlFor="password" className="col-start-1 row-start-1">
                                Password
                            </FieldLabel>
                            <div className="col-span-2">
                                <PasswordInput id="password" name="password" autoComplete="current-password" required />
                            </div>
                            <FieldError className="col-span-2">{errors.password}</FieldError>
                            <Link
                                href="/forgot-password"
                                className="col-start-2 row-start-1 w-auto! text-sm leading-snug text-muted-foreground underline-offset-4 hover:text-foreground hover:underline"
                            >
                                Forgot your password?
                            </Link>
                        </Field>
                        <Field orientation="horizontal">
                            <input
                                id="remember"
                                name="remember"
                                type="checkbox"
                                value="1"
                                className="size-4 accent-primary"
                            />
                            <FieldLabel htmlFor="remember" className="font-normal">
                                Remember me
                            </FieldLabel>
                        </Field>
                        <SubmitButton processing={processing}>Log in</SubmitButton>
                    </FieldGroup>
                )}
            </Form>
        </AuthLayout>
    );
}
