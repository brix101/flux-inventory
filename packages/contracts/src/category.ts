import { Effect, Schema } from "effect";

import { CategoryId } from "./baseSchemas.ts";
import { PaginationMeta, SearchParamsSchema } from "./pagination.ts";

export class Category extends Schema.Class<Category>("Category")({
  id: CategoryId,
  name: Schema.NonEmptyString,
  description: Schema.NullOr(Schema.String),
  color: Schema.String,
  path: Schema.String,
}) {}

export class CaregoryWithParent extends Schema.Class<CaregoryWithParent>("CaregoryWithParent")({
  ...Category.fields,
  parent: Schema.NullOr(Category),
}) {}

export class CategoryList extends Schema.Class<CategoryList>("CategoryList")({
  items: Schema.Array(CaregoryWithParent),
  meta: PaginationMeta,
}) {}

export const CreateCategoryInput = Schema.Struct({
  name: Schema.String.check(
    Schema.isNonEmpty({ message: "Name is required" }),
    Schema.isMaxLength(100, { message: "Name cannot exceed 100 characters" }),
  ),
  description: Schema.String.check(
    Schema.isMaxLength(500, { message: "Description cannot exceed 500 characters" }),
  ),
  parentId: Schema.optionalKey(Schema.String),
  color: Schema.String.check(
    Schema.isPattern(/^#([0-9a-fA-F]{3}|[0-9a-fA-F]{6})$/, {
      message: "Color must be a valid hex code",
    }),
  ),
});
export type CreateCategoryInput = typeof CreateCategoryInput.Type;

export const CategorySearchParamsSchema = Schema.Struct({
  ...SearchParamsSchema.fields,
  sort: Schema.optionalKey(Schema.String).pipe(
    Schema.withDecodingDefaultTypeKey(Effect.succeed("name.asc")),
  ),
});
export type CategorySearchParams = typeof CategorySearchParamsSchema.Type;
