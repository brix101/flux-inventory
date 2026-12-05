import { Link } from '@inertiajs/react';
import { Fragment } from 'react';

import {
    Breadcrumb,
    BreadcrumbItem,
    BreadcrumbLink,
    BreadcrumbList,
    BreadcrumbPage,
    BreadcrumbSeparator,
} from '@/components/ui/breadcrumb';
import type { Crumb } from '@/lib/navigation';

/** The top bar trail; on narrow screens only the last crumb shows. */
export function AppBreadcrumbs({ trail }: { trail: Crumb[] }) {
    return (
        <Breadcrumb className="min-w-0">
            <BreadcrumbList className="flex-nowrap">
                {trail.map((crumb, index) => {
                    const last = index === trail.length - 1;

                    return (
                        <Fragment key={`${index}-${crumb.label}`}>
                            {index > 0 && <BreadcrumbSeparator className="hidden md:inline-flex" />}
                            <BreadcrumbItem className={last ? 'min-w-0' : 'hidden md:inline-flex'}>
                                {last || !crumb.href ? (
                                    <BreadcrumbPage className={last ? 'truncate' : 'text-muted-foreground'}>
                                        {crumb.label}
                                    </BreadcrumbPage>
                                ) : (
                                    <BreadcrumbLink render={<Link href={crumb.href} />}>{crumb.label}</BreadcrumbLink>
                                )}
                            </BreadcrumbItem>
                        </Fragment>
                    );
                })}
            </BreadcrumbList>
        </Breadcrumb>
    );
}
