import { joinNames } from './product-cards';
import type { CompanyName } from '@/types/catalog';

/** "Beta Trading also buys this.", for the confirm before changing a price other companies order at. */
export function usedByText(usedBy: CompanyName[]): string {
    return `${joinNames(usedBy.map((company) => company.name))} also ${usedBy.length > 1 ? 'buy' : 'buys'} this.`;
}

/** "7 days", "1 day", or a dash without a lead time. */
export function leadTimeText(days: number | null): string {
    if (days === null) return '—';
    return `${days} ${days === 1 ? 'day' : 'days'}`;
}
