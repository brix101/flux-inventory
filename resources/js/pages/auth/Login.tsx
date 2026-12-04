import { Form, Link } from '@inertiajs/react';

import { Button } from '@/components/ui/button';
import { Field, FieldError, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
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
                        <Field data-invalid={!!errors.password}>
                            <div className="flex items-center">
                                <FieldLabel htmlFor="password">Password</FieldLabel>
                                <Link
                                    href="/forgot-password"
                                    className="ml-auto text-sm underline-offset-4 hover:underline"
                                >
                                    Forgot your password?
                                </Link>
                            </div>
                            <Input
                                id="password"
                                name="password"
                                type="password"
                                autoComplete="current-password"
                                required
                            />
                            <FieldError>{errors.password}</FieldError>
                        </Field>
                        <Field orientation="horizontal">
                            <input id="remember" name="remember" type="checkbox" value="1" className="size-4" />
                            <FieldLabel htmlFor="remember" className="font-normal">
                                Remember me
                            </FieldLabel>
                        </Field>
                        <Button type="submit" disabled={processing} className="w-full">
                            Log in
                        </Button>
                    </FieldGroup>
                )}
            </Form>
        </AuthLayout>
    );
}
