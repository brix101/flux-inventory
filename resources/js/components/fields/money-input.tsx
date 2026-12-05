import { useCompany } from '@/hooks/use-company';
import { currencySymbol } from '@/lib/money';

import { DecimalInput, type DecimalInputProps } from './decimal-input';

/**
 * An amount (scale 2, the default) or a unit price or cost (scale 4), as a string in and out, with the company's
 * currency symbol in front. React never does money arithmetic: the server calculates every total.
 */
export function MoneyInput({
    scale = 2,
    currency,
    ...props
}: DecimalInputProps & { scale?: 2 | 4; currency?: string }) {
    const company = useCompany();

    return <DecimalInput {...props} scale={scale} before={currencySymbol(currency ?? company.currency)} />;
}
