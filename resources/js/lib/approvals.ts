/** Approvals (Sprint 14): pure helpers for the approval bar and its dialogs. */

import type { ApprovableType, Approval } from '@/types/purchasing';

/** The server's limit on a request's note and a refusal's reason, in characters. */
export const APPROVAL_NOTE_MAX_CHARS = 500;

/** A note's length as the server counts it: characters, after trimming the ends. */
export function approvalNoteLength(note: string): number {
    return Array.from(note.trim()).length;
}

/** The endpoint listing who Request approval may pick, such as `/alpha/approvers?type=purchase_order&id=12`. */
export function approversUrl(companyCode: string, type: ApprovableType, id: number): string {
    const query = new URLSearchParams({ type, id: String(id) });

    return `/${companyCode}/approvers?${query.toString()}`;
}

/**
 * The approval's reasons as one line for the bar: "Over Dana Lim's limit · Dana Lim's own purchase
 * order". The server words each reason for the viewer (`approvals::reason_text`).
 */
export function approvalReasonsLine(approval: Approval): string {
    return approval.reasons.map((reason) => reason.text).join(' · ');
}

/**
 * The bar's headline for the current approval, or `null` when there is nothing to say (none yet,
 * or a withdrawn one: the document is a plain draft again).
 */
export function approvalHeadline(approval: Approval | null, viewerIsRequester: boolean): string | null {
    if (approval === null) {
        return null;
    }
    switch (approval.state) {
        case 'open':
            if (viewerIsRequester) return 'Waiting for approval';
            return approval.requestedBy ? `${approval.requestedBy} asks for approval` : 'Waiting for approval';
        case 'approved':
            return approval.decidedBy ? `Approved by ${approval.decidedBy}` : 'Approved';
        case 'refused':
            return approval.decidedBy ? `Refused by ${approval.decidedBy}` : 'Refused';
        default:
            return null;
    }
}

/**
 * The toast when the server refuses a step outright (no field to show it next to). `0` is a
 * network error. An expired session (419) comes back with a `status` notice instead.
 */
export function approvalError(status: number): string {
    switch (status) {
        case 429:
            return 'Too many tries in the last minute. Wait a moment and try again.';
        case 403:
            return 'You can’t do this anymore. Reload the page to see where it stands.';
        case 404:
            return 'This document no longer exists here.';
        case 0:
            return 'It couldn’t be sent. Check your connection and try again.';
        default:
            return 'It couldn’t be sent. Try again.';
    }
}
