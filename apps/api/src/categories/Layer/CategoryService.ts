import {
  Category,
  CategoryId,
  CategoryList,
  CreateCategoryInput,
  SortBySchema,
  User,
  type SearchParams,
} from "@flux/contracts";
import { asc, count, desc, getTableColumns, sql, SQL } from "drizzle-orm";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Schema from "effect/Schema";

import { categories } from "../../database/schema/inventory-schema.ts";
import { DatabaseService } from "../../database/Services/DatabaseService.ts";
import { CategoryService, type CategoryServiceShape } from "../Services/CategoryService.ts";

const columns = getTableColumns(categories);

const makeCategoryService = Effect.gen(function* () {
  const db = yield* DatabaseService;

  const list = Effect.fn("CategoryService.list")(function* (query: SearchParams) {
    const { page = 1, size = 20, sort = "", q } = query;
    const [column, direction] = yield* Schema.decodeEffect(SortBySchema)(sort).pipe(
      Effect.catch(() => Effect.succeed(["name", "desc"] as const)),
    );

    return yield* db
      .use((client) =>
        client.transaction(async (tx) => {
          const orderBy: SQL<unknown>[] = [];
          if (column in columns) {
            const sortedColumn = columns[column as keyof typeof columns];
            const sortDirection = direction === "asc" ? asc : desc;
            orderBy.push(sortDirection(sortedColumn));
          }

          const where = q ? sql`${categories.name} ilike ${`%${q}%`}` : undefined;

          const nameSortBase = sql`lower(regexp_replace(${categories.name}, '[0-9]+', '', 'g'))`;
          const nameSortNumber = sql`NULLIF(regexp_replace(${categories.name}, '[^0-9]', '', 'g'), '')::INTEGER`;

          const items = await tx.query.categories.findMany({
            where,
            with: {
              parent: true,
            },
            limit: size,
            offset: (page - 1) * size,
            orderBy:
              column === "name"
                ? direction === "asc"
                  ? [
                      asc(nameSortBase),
                      asc(sql`COALESCE(${nameSortNumber}, 2147483647)`),
                      asc(categories.name),
                    ]
                  : [
                      desc(nameSortBase),
                      desc(sql`COALESCE(${nameSortNumber}, -1)`),
                      desc(categories.name),
                    ]
                : orderBy,
          });

          const total = await tx
            .select({
              count: count(),
            })
            .from(categories)
            .where(where)
            .execute()
            .then((res) => res[0]?.count ?? 0);

          return {
            items,
            meta: {
              total,
              page,
              size,
              totalPages: Math.ceil(total / size),
              previousPage: page > 1 ? page - 1 : null,
              nextPage: page * size < total ? page + 1 : null,
            },
          };
        }),
      )
      .pipe(
        Effect.flatMap(Schema.decodeEffect(CategoryList)),
        Effect.withSpan("CategoryService.list", { attributes: { query } }),
        Effect.catchTags({
          DatabaseError: Effect.die,
          SchemaError: Effect.die,
        }),
      );
  });

  const getById = Effect.fn("CategoryService.getById")(function* (id: CategoryId) {
    if (!id || id === "") {
      return null;
    }

    return yield* db
      .use((client) =>
        client.query.categories.findFirst({
          where: (fields, { eq }) => eq(fields.id, id),
          with: {
            parent: true,
          },
        }),
      )
      .pipe(
        Effect.map((res) => res ?? null),
        Effect.flatMap(Schema.decodeEffect(Schema.NullOr(Category))),
        Effect.withSpan("CategoryService.getById", { attributes: { id } }),
        Effect.catchTags({
          DatabaseError: Effect.die,
          SchemaError: Effect.die,
        }),
      );
  });

  const create = Effect.fn("CategoryService.create")(function* (
    user: User,
    payload: CreateCategoryInput,
  ) {
    let parent: Category | null = null;
    if (payload.parentId) {
      parent = yield* getById(CategoryId.make(payload.parentId ?? ""));
    }

    return yield* db
      .use(async (client) => {
        const [newCategory] = await client
          .insert(categories)
          .values({
            ...payload,
            path: `${parent?.path ?? ""}/${payload.name.toLowerCase().replace(/\s+/g, "-")}`,
          })
          .returning();

        return {
          ...newCategory!,
          parent,
        };
      })
      .pipe(
        Effect.flatMap(Schema.decodeEffect(Category)),
        Effect.withSpan("CategoryService.create", { attributes: { user, payload } }),
        Effect.catchTags({
          DatabaseError: Effect.die,
          SchemaError: Effect.die,
        }),
      );
  });

  return {
    list,
    create,
    getById,
  } satisfies CategoryServiceShape;
});

export const CategoryServiceLive = Layer.effect(CategoryService, makeCategoryService);
