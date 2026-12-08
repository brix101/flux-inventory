/** "A", "A and B", "A, B and C". */
export function joinNames(names: string[]) {
    return names.length > 1 ? `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}` : (names[0] ?? '');
}

/**
 * The shared card's description: who uses the product, this company first. `usedBy` are the other
 * companies with settings for it (never this one).
 */
export function sharedDetailsText(companyName: string, usedBy: { name: string }[]) {
    if (usedBy.length === 0) {
        return `Only ${companyName} uses it so far. Other companies would see the same details.`;
    }
    const names = [companyName, ...usedBy.map((company) => company.name)];

    return `Used by ${joinNames(names)}: a change here updates ${names.length === 2 ? 'both' : 'all of them'}.`;
}

/** The company card's description, naming only the fields it shows. */
export function companySettingsText(companyName: string, fields: { cost: boolean; reorderLevel: boolean }) {
    const held = ['Sale price', fields.cost && 'cost', fields.reorderLevel && 'reorder level', 'purchase unit'].filter(
        (field): field is string => typeof field === 'string',
    );

    return `${joinNames(held)} for ${companyName}. Other companies set their own.`;
}
