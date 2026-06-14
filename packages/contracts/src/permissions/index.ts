import type { UserRole } from "../auth.ts";

export const PERMISSIONS = {
  DASHBOARD_VIEW: "dashboard:view",

  PRODUCTS_VIEW: "products:view",
  PRODUCTS_CREATE: "products:create",
  PRODUCTS_EDIT: "products:edit",
  PRODUCTS_DELETE: "products:delete",

  CATEGORIES_VIEW: "categories:view",
  CATEGORIES_CREATE: "categories:create",
  CATEGORIES_EDIT: "categories:edit",
  CATEGORIES_DELETE: "categories:delete",

  SUPPLIERS_VIEW: "suppliers:view",
  SUPPLIERS_CREATE: "suppliers:create",
  SUPPLIERS_EDIT: "suppliers:edit",
  SUPPLIERS_DELETE: "suppliers:delete",

  LOCATIONS_VIEW: "locations:view",
  LOCATIONS_CREATE: "locations:create",
  LOCATIONS_EDIT: "locations:edit",
  LOCATIONS_DELETE: "locations:delete",

  PURCHASE_ORDERS_VIEW: "purchase-orders:view",
  PURCHASE_ORDERS_CREATE: "purchase-orders:create",
  PURCHASE_ORDERS_EDIT: "purchase-orders:edit",
  PURCHASE_ORDERS_APPROVE: "purchase-orders:approve",
  PURCHASE_ORDERS_RECEIVE: "purchase-orders:receive",
  PURCHASE_ORDERS_CANCEL: "purchase-orders:cancel",

  REQUISITIONS_VIEW: "requisitions:view",
  REQUISITIONS_CREATE: "requisitions:create",
  REQUISITIONS_EDIT: "requisitions:edit",
  REQUISITIONS_APPROVE: "requisitions:approve",
  REQUISITIONS_REJECT: "requisitions:reject",
  REQUISITIONS_FULFILL: "requisitions:fulfill",
  REQUISITIONS_CANCEL: "requisitions:cancel",

  STOCK_LEVELS_VIEW: "stock-levels:view",
  STOCK_LEVELS_EDIT: "stock-levels:edit",

  STOCK_MOVEMENTS_VIEW: "stock-movements:view",
  STOCK_MOVEMENTS_CREATE: "stock-movements:create",
  STOCK_MOVEMENTS_TRANSFER: "stock-movements:transfer",
  STOCK_MOVEMENTS_ADJUST: "stock-movements:adjust",

  AUDIT_LOGS_VIEW: "audit-logs:view",

  USERS_VIEW: "users:view",
  USERS_MANAGE: "users:manage",
  ROLES_MANAGE: "roles:manage",

  SETTINGS_VIEW: "settings:view",
  SETTINGS_EDIT: "settings:edit",
} as const;

export type Permission = (typeof PERMISSIONS)[keyof typeof PERMISSIONS];

export const ROLE_PERMISSIONS: Record<UserRole, ReadonlyArray<Permission>> = {
  user: [
    PERMISSIONS.DASHBOARD_VIEW,
    PERMISSIONS.PRODUCTS_VIEW,
    PERMISSIONS.CATEGORIES_VIEW,
    PERMISSIONS.SUPPLIERS_VIEW,
    PERMISSIONS.LOCATIONS_VIEW,
    PERMISSIONS.PURCHASE_ORDERS_VIEW,
    PERMISSIONS.REQUISITIONS_VIEW,
    PERMISSIONS.STOCK_LEVELS_VIEW,
    PERMISSIONS.STOCK_MOVEMENTS_VIEW,
  ],
  admin: Object.values(PERMISSIONS),
};
