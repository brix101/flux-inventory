import { Schema } from "effect";
import { HttpApiEndpoint, HttpApiGroup } from "effect/unstable/httpapi";
import * as HttpApi from "effect/unstable/httpapi/HttpApi";

import { ProductId } from "./baseSchemas.ts";
import { Category, CategoryList, CreateCategoryInput } from "./category.ts";
import { AuthMiddleware } from "./middleware/auth.ts";
import { SearchParamsSchema } from "./pagination.ts";
import { ProductList, CreateProductInput, ProductVariantWithProduct } from "./product.ts";
import { PurchaseOrderList } from "./purchaseOrders.ts";

export class ProductApi extends HttpApiGroup.make("products")
  .add(
    HttpApiEndpoint.get("list", "/", {
      query: SearchParamsSchema,
      success: ProductList,
    }),
    HttpApiEndpoint.post("create", "/", {
      payload: CreateProductInput,
      success: ProductVariantWithProduct,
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

export class CategoryApi extends HttpApiGroup.make("categories")
  .add(
    HttpApiEndpoint.get("list", "/", {
      query: SearchParamsSchema,
      success: CategoryList,
    }),
    HttpApiEndpoint.post("create", "/", {
      payload: CreateCategoryInput,
      success: Category,
    }),
  )
  .prefix("/categories") {}

export class Api extends HttpApi.make("Api")
  .add(CategoryApi, ProductApi, PurchaseOrderApi)
  .middleware(AuthMiddleware)
  .prefix("/api") {}
