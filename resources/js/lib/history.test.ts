import { describe as group, expect, it } from 'vite-plus/test';

import type { HistoryEntry } from '@/types';

import { describe, eventLabels, recordLabels } from './history';

function entry(event: string, recordType: string, recordLabel = 'Hex bolt M8'): HistoryEntry {
    return {
        id: 1,
        event,
        userName: 'Ana Reyes',
        recordType,
        recordLabel,
        changes: [],
        createdAt: '2026-12-08T00:00:00Z',
    };
}

group('describe', () => {
    it('names the catalog record types', () => {
        expect(describe(entry('updated', 'product'))).toBe('changed product Hex bolt M8');
        expect(describe(entry('updated', 'product_settings'))).toBe('changed product settings Hex bolt M8');
        expect(describe(entry('created', 'category', 'Hardware'))).toBe('created category Hardware');
        expect(describe(entry('deleted', 'unit', 'Box of 12'))).toBe('deleted unit Box of 12');
    });

    it('reads archiving and hiding as people say them', () => {
        expect(describe(entry('product.archived', 'product'))).toBe('archived product Hex bolt M8');
        expect(describe(entry('product.restored', 'product'))).toBe('restored product Hex bolt M8');
        expect(describe(entry('product.hidden', 'product_settings'))).toBe('hid product Hex bolt M8 in this company');
        expect(describe(entry('product.shown', 'product_settings'), false)).toBe('showed in this company');
    });

    it('reads image changes and exports', () => {
        expect(describe(entry('product.image_changed', 'product'))).toBe('changed the image of product Hex bolt M8');
        expect(describe(entry('product.image_removed', 'product'), false)).toBe('removed the image');
        expect(describe(entry('product.image_failed', 'product'))).toBe(
            "uploaded an image for product Hex bolt M8 that couldn't be processed",
        );
        expect(describe(entry('data.exported', 'company', 'Alpha Trading'))).toBe('exported a list from Alpha Trading');
    });

    it('reads stock moves and archiving locations', () => {
        expect(describe(entry('stock.received', 'stock_move'))).toBe('received stock of Hex bolt M8');
        expect(describe(entry('stock.adjusted', 'stock_move'), false)).toBe('adjusted stock');
        expect(describe(entry('stock.transferred', 'stock_move'))).toBe('transferred stock of Hex bolt M8');
        expect(describe(entry('location.archived', 'location', 'WH/Shelf A'))).toBe('archived location WH/Shelf A');
        expect(describe(entry('warehouse.restored', 'warehouse', 'North'))).toBe('restored warehouse North');
    });

    it('reads contact changes, archiving and hiding', () => {
        expect(describe(entry('updated', 'partner', 'Acme Trading'))).toBe('changed contact Acme Trading');
        expect(describe(entry('updated', 'partner_settings', 'Acme Trading'))).toBe(
            'changed contact settings Acme Trading',
        );
        expect(describe(entry('partner.archived', 'partner', 'Acme Trading'))).toBe('archived contact Acme Trading');
        expect(describe(entry('partner.restored', 'partner', 'Acme Trading'), false)).toBe('restored');
        expect(describe(entry('partner.hidden', 'partner_settings', 'Acme Trading'))).toBe(
            'hid contact Acme Trading in this company',
        );
        expect(describe(entry('partner.shown', 'partner_settings', 'Acme Trading'), false)).toBe(
            'showed in this company',
        );
    });

    it('names the attachment on its record and in the Audit log', () => {
        const removed = entry('attachment.removed', 'attachment', 'check-photo.jpg');
        expect(describe(removed, false)).toBe('removed the attachment check-photo.jpg');
        expect(describe(removed)).toBe('removed the attachment check-photo.jpg');
        expect(describe(entry('attachment.deleted', 'attachment', 'invoice.pdf'), false)).toBe(
            'deleted the attachment invoice.pdf for good',
        );
        expect(recordLabels.attachment).toBe('Attachment');
    });

    it('reads each requisition step and names its lines', () => {
        const step = (event: string) => describe(entry(event, 'requisition', 'REQ2600003'));
        expect(step('requisition.approval_requested')).toBe('asked to approve requisition REQ2600003');
        expect(step('requisition.approved')).toBe('approved requisition REQ2600003');
        expect(step('requisition.refused')).toBe('refused requisition REQ2600003');
        expect(step('requisition.approval_withdrawn')).toBe('withdrew the approval request for requisition REQ2600003');
        expect(step('requisition.reset_to_draft')).toBe('set back to draft requisition REQ2600003');
        expect(step('requisition.cancelled')).toBe('cancelled requisition REQ2600003');
        expect(step('requisition.ordered')).toBe('created purchase orders from requisition REQ2600003');
        expect(describe(entry('requisition.ordered', 'requisition', 'REQ2600003'), false)).toBe(
            'created purchase orders from',
        );
        expect(describe(entry('created', 'requisition_line'))).toBe('created requisition line Hex bolt M8');
        expect(eventLabels['requisition.ordered']).toBe('Ordered');
        expect(recordLabels.requisition).toBe('Requisition');
        expect(recordLabels.requisition_line).toBe('Requisition line');
    });

    it('reads pricelist archiving and names its rules', () => {
        expect(describe(entry('pricelist.archived', 'pricelist', 'Wholesale'))).toBe('archived pricelist Wholesale');
        expect(describe(entry('pricelist.restored', 'pricelist', 'Wholesale'))).toBe('restored pricelist Wholesale');
        expect(describe(entry('created', 'pricelist_item', 'All products'))).toBe(
            'created pricelist rule All products',
        );
        expect(describe(entry('updated', 'pricelist_item'))).toBe('changed pricelist rule Hex bolt M8');
        expect(eventLabels['pricelist.archived']).toBe('Pricelist archived');
        expect(eventLabels['pricelist.restored']).toBe('Pricelist restored');
        expect(recordLabels.pricelist).toBe('Pricelist');
        expect(recordLabels.pricelist_item).toBe('Pricelist rule');
    });

    it('names taxes', () => {
        expect(describe(entry('created', 'tax', 'VAT 12%'))).toBe('created tax VAT 12%');
        expect(describe(entry('updated', 'tax', 'VAT 12%'))).toBe('changed tax VAT 12%');
        expect(recordLabels.tax).toBe('Tax');
    });
});

group('labels', () => {
    it('cover the catalog events and record types', () => {
        for (const key of [
            'product.archived',
            'product.restored',
            'product.hidden',
            'product.shown',
            'product.image_changed',
            'product.image_removed',
            'product.image_failed',
            'data.exported',
        ]) {
            expect(eventLabels[key]).toBeTruthy();
        }
        for (const key of [
            'stock.received',
            'stock.adjusted',
            'stock.transferred',
            'location.archived',
            'location.restored',
            'warehouse.archived',
            'warehouse.restored',
        ]) {
            expect(eventLabels[key]).toBeTruthy();
        }
        for (const key of ['partner.archived', 'partner.restored', 'partner.hidden', 'partner.shown']) {
            expect(eventLabels[key]).toBeTruthy();
        }
        for (const key of [
            'product',
            'product_settings',
            'category',
            'unit',
            'stock_move',
            'location',
            'warehouse',
            'partner',
            'partner_settings',
        ]) {
            expect(recordLabels[key]).toBeTruthy();
        }
    });
});
