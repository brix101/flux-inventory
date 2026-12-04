import { Head, usePage } from '@inertiajs/react';
import { PackageIcon } from 'lucide-react';
import type { ReactNode } from 'react';

import { Providers } from '@/components/providers';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import type { SharedProps } from '@/types';

interface Props {
    title: string;
    description?: string;
    children: ReactNode;
}

export function AuthLayout({ title, description, children }: Props) {
    const { name, status } = usePage<SharedProps>().props;

    return (
        <Providers>
            <Head title={title} />
            <div className="flex min-h-svh flex-col items-center justify-center gap-6 bg-muted p-6 md:p-10">
                <div className="flex w-full max-w-sm flex-col gap-6">
                    <div className="flex items-center gap-2 self-center font-medium">
                        <div className="flex size-6 items-center justify-center rounded-md bg-primary text-primary-foreground">
                            <PackageIcon className="size-4" />
                        </div>
                        {name}
                    </div>
                    {status && (
                        <Alert>
                            <AlertDescription>{status}</AlertDescription>
                        </Alert>
                    )}
                    <Card>
                        <CardHeader className="text-center">
                            <CardTitle className="text-xl">{title}</CardTitle>
                            {description && <CardDescription>{description}</CardDescription>}
                        </CardHeader>
                        <CardContent>{children}</CardContent>
                    </Card>
                </div>
            </div>
        </Providers>
    );
}
