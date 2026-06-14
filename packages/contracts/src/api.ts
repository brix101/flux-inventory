import { Schema } from "effect";
import { HttpApiEndpoint, HttpApiGroup } from "effect/unstable/httpapi";
import * as HttpApi from "effect/unstable/httpapi/HttpApi";

import { AuditLogList } from "./auditLog.ts";
import { ProductId } from "./baseSchemas.ts";
import {
  Category,
  CategoryList,
  CategorySearchParamsSchema,
  CreateCategoryInput,
} from "./category.ts";
import { Forbidden } from "./http.ts";
import { AuthMiddleware } from "./middleware/auth.ts";
import { SearchParamsSchema } from "./pagination.ts";
import { PermissionList, UserPermissionList } from "./permission.ts";
import { ProductList, CreateProductInput, ProductVariantWithProduct } from "./product.ts";
import { PurchaseOrderList } from "./purchaseOrders.ts";

export class AuditLogApi extends HttpApiGroup.make("auditLogs")
  .add(
    HttpApiEndpoint.get("list", "/:entity", {
      params: Schema.Struct({
        entity: Schema.String,
      }),
      query: Schema.Struct({
        id: Schema.String,
      }),
      success: AuditLogList,
    }),
  )
  .prefix("/audit-logs") {}

export class CategoryApi extends HttpApiGroup.make("categories")
  .add(
    HttpApiEndpoint.get("list", "/", {
      query: CategorySearchParamsSchema,
      success: CategoryList,
    }),
    HttpApiEndpoint.post("create", "/", {
      payload: CreateCategoryInput,
      success: Category,
    }),
  )
  .prefix("/categories") {}

export class ProductApi extends HttpApiGroup.make("products")
  .add(
    HttpApiEndpoint.get("list", "/", {
      query: SearchParamsSchema,
      success: ProductList,
      error: Forbidden,
    }),
    HttpApiEndpoint.post("create", "/", {
      payload: CreateProductInput,
      success: ProductVariantWithProduct,
      error: Forbidden,
    }),
    HttpApiEndpoint.get("getById", "/:id", {
      params: Schema.Struct({ id: ProductId }),
      success: Schema.NullishOr(ProductVariantWithProduct),
    }),
  )
  .prefix("/products") {}

export class PurchaseOrderApi extends HttpApiGroup.make("purchaseOrders")
  .add(
    HttpApiEndpoint.get("list", "/", {
      query: SearchParamsSchema,
      success: PurchaseOrderList,
    }),
  )
  .prefix("/purchase-orders") {}

export class PermissionApi extends HttpApiGroup.make("permissions")
  .add(
    HttpApiEndpoint.get("list", "/", {
      success: PermissionList,
      error: Forbidden,
    }),
  )
  .prefix("/permissions") {}

export class UserApi extends HttpApiGroup.make("users")
  .add(
    HttpApiEndpoint.get("permissions", "/permissions", {
      success: UserPermissionList,
      error: Forbidden,
    }),
  )
  .prefix("/users") {}

export class Api extends HttpApi.make("Api")
  .add(AuditLogApi, CategoryApi, ProductApi, PurchaseOrderApi, PermissionApi, UserApi)
  .middleware(AuthMiddleware)
  .prefix("/api") {}
