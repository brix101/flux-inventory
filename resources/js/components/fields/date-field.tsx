import type { ComponentProps } from 'react';

import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { useCompany } from '@/hooks/use-company';
import { todayIn } from '@/lib/dates';

type Props = Omit<ComponentProps<'input'>, 'value' | 'onChange' | 'type'> & {
    /** `YYYY-MM-DD`, or `""` when empty. */
    value: string;
    onChange: (value: string) => void;
};

/** A date as `YYYY-MM-DD` in a native date input, with "Today" in the company's timezone (not the browser's). */
export function DateField({ value, onChange, disabled, className, ...props }: Props) {
    const company = useCompany();

    return (
        <div className="flex gap-2">
            <Input
                {...props}
                type="date"
                className={className}
                disabled={disabled}
                value={value}
                onChange={(event) => onChange(event.target.value)}
            />
            <Button
                type="button"
                variant="outline"
                disabled={disabled}
                onClick={() => onChange(todayIn(company.timezone))}
            >
                Today
            </Button>
        </div>
    );
}
