import { router } from '@inertiajs/react';

import { Button } from '@/components/ui/button';
import { AuthLayout } from '@/layouts/auth-layout';

export default function NoCompany() {
    return (
        <AuthLayout
            title="No company yet"
            description="Your account isn't part of any company. Ask an admin to invite you."
        >
            <Button variant="outline" className="w-full" onClick={() => router.post('/logout')}>
                Log out
            </Button>
        </AuthLayout>
    );
}
