import { describe, expect, it } from 'vite-plus/test';

import type { SharedCompany } from '@/types';

import { currentCompanyOf } from './use-company';

const alpha: SharedCompany = { id: 1, name: 'Alpha', code: 'alpha', currency: 'PHP', timezone: 'Asia/Manila' };
const beta: SharedCompany = { id: 2, name: 'Beta', code: 'beta', currency: 'USD', timezone: 'America/New_York' };

describe('currentCompanyOf', () => {
    it('finds the company the page marks as current', () => {
        expect(currentCompanyOf({ companies: [alpha, beta], currentCompanyId: 2 })).toBe(beta);
    });

    it('is null outside a company or without shared props', () => {
        expect(currentCompanyOf({ companies: [alpha, beta], currentCompanyId: null })).toBeNull();
        expect(currentCompanyOf({ companies: [alpha], currentCompanyId: 2 })).toBeNull();
        expect(currentCompanyOf({})).toBeNull();
    });
});
