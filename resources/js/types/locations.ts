/** Warehouses and their flat locations (Sprint 8). Each company has its own. */

/** A row of the Locations list, grouped by warehouse (`groupKey` is the warehouse id). */
export interface LocationRow {
    id: number;
    name: string;
    /** "WH/Shelf A". */
    fullName: string;
    warehouseId: number;
    active: boolean;
    isMain: boolean;
    /** Products with stock on hand here; sent only with `stock-levels:view`. */
    productCount?: number;
    groupKey: string;
}

/** A warehouse in the list's summary and the location form's select. */
export interface WarehouseOption {
    id: number;
    name: string;
    code: string;
    active: boolean;
    locationCount: number;
}

export interface LocationDetail {
    id: number;
    name: string;
    fullName: string;
    warehouseId: number;
    warehouseName: string;
    warehouseActive: boolean;
    active: boolean;
    isMain: boolean;
    /** Stock levels or moves point at it: it can't be deleted or moved to another warehouse. */
    used: boolean;
    /** Products with stock on hand here; sent only with `stock-levels:view`. */
    productCount?: number;
    /** Why it can't be archived now, or `null`. */
    archiveBlocker: string | null;
}

export interface WarehouseDetail {
    id: number;
    name: string;
    code: string;
    active: boolean;
    /** Holds the company's main location. */
    isMain: boolean;
    /** Why it can't be archived now, or `null`. */
    archiveBlocker: string | null;
}

/** One of a warehouse's locations, on its page. */
export interface WarehouseLocation {
    id: number;
    fullName: string;
    active: boolean;
    isMain: boolean;
}
