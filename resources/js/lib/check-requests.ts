/** Ask to check (Sprint 12): pure helpers for the dialog. */

/** The server's limit on a message, in characters (not UTF-16 units: an emoji counts once). */
export const CHECK_MESSAGE_MAX_CHARS = 500;

/** A message's length as the server counts it: characters, after trimming the ends. */
export function checkMessageLength(message: string): number {
    return Array.from(message.trim()).length;
}

/**
 * The toast when the server refuses a request outright (no field to show it next to), so the
 * record page stays with its unsaved edits instead of turning into the Error page. `0` is a
 * network error. An expired session (419) is sent back with a `status` notice instead.
 */
export function checkRequestError(status: number): string {
    switch (status) {
        case 429:
            return 'You have asked many people in the last minute. Wait a moment and try again.';
        case 403:
            return 'You can no longer see this record, so you can’t ask anyone to check it.';
        case 404:
            return 'This record no longer exists.';
        case 0:
            return 'The request couldn’t be sent. Check your connection and try again.';
        default:
            return 'The request couldn’t be sent. Try again.';
    }
}
