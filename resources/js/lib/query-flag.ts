/** Whether the URL's query string sets `name=1` (`/alpha/settings/users?invite=1`). */
export function hasQueryFlag(url: string, name: string): boolean {
    return queryOf(url).get(name) === '1';
}

/** The URL without the `name` parameter, keeping the rest of the query string and the hash. */
export function withoutQueryParam(url: string, name: string): string {
    const [beforeHash, hash] = splitOnce(url, '#');
    const [path, query] = splitOnce(beforeHash, '?');
    const params = new URLSearchParams(query ?? '');
    params.delete(name);
    const rest = params.toString();

    return path + (rest ? `?${rest}` : '') + (hash !== undefined ? `#${hash}` : '');
}

function queryOf(url: string): URLSearchParams {
    return new URLSearchParams(splitOnce(splitOnce(url, '#')[0], '?')[1] ?? '');
}

function splitOnce(value: string, separator: string): [string, string | undefined] {
    const at = value.indexOf(separator);

    return at === -1 ? [value, undefined] : [value.slice(0, at), value.slice(at + 1)];
}
