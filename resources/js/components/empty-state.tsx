import type { LucideIcon } from 'lucide-react';
import { isValidElement, type ReactNode } from 'react';

import { Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from '@/components/ui/empty';

interface Props {
    /** A Lucide icon component (`UsersIcon`) or an element (`<UsersIcon />`). */
    icon?: LucideIcon | ReactNode;
    title: string;
    description?: ReactNode;
    /** A button or link, such as "Clear filters" or "+ New". */
    action?: ReactNode;
}

export function EmptyState({ icon, title, description, action }: Props) {
    const Icon = icon && !isValidElement(icon) ? (icon as LucideIcon) : null;

    return (
        <Empty>
            <EmptyHeader>
                {icon && <EmptyMedia variant="icon">{Icon ? <Icon /> : (icon as ReactNode)}</EmptyMedia>}
                <EmptyTitle>{title}</EmptyTitle>
                {description && <EmptyDescription>{description}</EmptyDescription>}
            </EmptyHeader>
            {action && <EmptyContent>{action}</EmptyContent>}
        </Empty>
    );
}
