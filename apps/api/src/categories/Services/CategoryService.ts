import type {
  Category,
  CategoryId,
  CategoryList,
  CategorySearchParams,
  CreateCategoryInput,
  User,
} from "@flux/contracts";

import * as Context from "effect/Context";
import * as Effect from "effect/Effect";

export interface CategoryServiceShape {
  readonly list: (query: CategorySearchParams) => Effect.Effect<CategoryList>;
  readonly create: (user: User, payload: CreateCategoryInput) => Effect.Effect<Category>;
  readonly getById: (id: CategoryId) => Effect.Effect<Category | null>;
}

export class CategoryService extends Context.Service<CategoryService, CategoryServiceShape>()(
  "@flux/api/categories/Services/CategoryService",
) {}
