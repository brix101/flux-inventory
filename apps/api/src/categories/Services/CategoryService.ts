import type {
  Category,
  CategoryList,
  CreateProductInput,
  SearchParams,
  User,
} from "@flux/contracts";

import * as Context from "effect/Context";
import * as Effect from "effect/Effect";

export interface CategoryServiceShape {
  readonly list: (query: SearchParams) => Effect.Effect<CategoryList>;
  readonly create: (user: User, payload: CreateProductInput) => Effect.Effect<Category>;
}

export class CategoryService extends Context.Service<CategoryService, CategoryServiceShape>()(
  "@flux/api/categories/Services/CategoryService",
) {}
