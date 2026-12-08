/** "A", "A and B", "A, B and C". */
export function joinNames(names: string[]) {
    return names.length > 1 ? `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}` : (names[0] ?? '');
}

/**
 * The shared card's description: which other companies use the record (product or contact), so a
 * change here reaches them. `usedBy` are the other active companies with settings for it, never
 * the current one, which may or may not use it itself.
 */
export function sharedDetailsText(usedBy: { name: string }[]) {
    if (usedBy.length === 0) {
        return 'No other company uses it yet. Every company sees the same details.';
    }

    return `Other companies using it: ${joinNames(usedBy.map((company) => company.name))}. A change here shows there too.`;
}

/** The company card's description, naming only the fields it shows. */
export function companySettingsText(companyName: string, fields: { cost: boolean; reorderLevel: boolean }) {
    const held = ['Sale price', fields.cost && 'cost', fields.reorderLevel && 'reorder level', 'purchase unit'].filter(
        (field): field is string => typeof field === 'string',
    );

    return `${joinNames(held)} for ${companyName}. Other companies set their own.`;
}
