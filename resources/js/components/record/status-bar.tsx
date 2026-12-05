import { ChevronRightIcon } from 'lucide-react';

import { cn } from '@/lib/utils';

export interface StatusStep {
    value: string;
    label: string;
}

interface Props {
    steps: StatusStep[];
    /** The `value` of the step the record is in. */
    current: string;
}

/** Where a record is in its workflow (Draft ▸ Confirmed ▸ Received). Display only: actions change the status. */
export function StatusBar({ steps, current }: Props) {
    const currentIndex = steps.findIndex((step) => step.value === current);

    return (
        <ol aria-label="Status" className="flex flex-wrap items-center gap-1 text-sm">
            {steps.map((step, index) => (
                <li key={step.value} className="flex items-center gap-1">
                    {index > 0 && <ChevronRightIcon aria-hidden className="size-4 text-muted-foreground" />}
                    <span
                        aria-current={index === currentIndex ? 'step' : undefined}
                        className={cn(
                            'rounded-md px-2 py-0.5',
                            index === currentIndex
                                ? 'bg-primary font-medium text-primary-foreground'
                                : 'text-muted-foreground',
                        )}
                    >
                        {step.label}
                    </span>
                </li>
            ))}
        </ol>
    );
}
