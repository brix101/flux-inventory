import { Schema } from "effect";

import { CategoryId } from "./baseSchemas.ts";
import { PaginationMeta } from "./pagination.ts";

export class Category extends Schema.Class<Category>("Category")({
  id: CategoryId,
  name: Schema.NonEmptyString,
  description: Schema.NullOr(Schema.String),
  color: Schema.NullOr(Schema.String),
}) {}

export class CategoryList extends Schema.Class<CategoryList>("CategoryList")({
  items: Schema.Array(Category),
  meta: PaginationMeta,
}) {}

export const CreateCategoryInput = Schema.Struct({
  name: Schema.String.check(
    Schema.isNonEmpty({ message: "Category name is required" }),
    Schema.isMaxLength(100, { message: "Category name cannot exceed 100 characters" }),
  ),
  description: Schema.String.check(
    Schema.isMaxLength(500, { message: "Description cannot exceed 500 characters" }),
  ),
  // color: Schema.String.check(Schema.isHexColor({ message: "Color must be a valid hex code" })),
});
export type CreateCategoryInput = typeof CreateCategoryInput.Type;
