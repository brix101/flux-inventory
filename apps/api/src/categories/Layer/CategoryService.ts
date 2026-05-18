import {
  Category,
  CategoryList,
  CreateCategoryInput,
  SortBySchema,
  User,
  type SearchParams,
} from "@flux/contracts";
import { asc, count, desc, getTableColumns, sql, SQL } from "drizzle-orm";
import * as Duration from "effect/Duration";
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

    yield* Effect.sleep(Duration.seconds(3));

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

          const items = await tx.query.categories.findMany({
            limit: size,
            offset: (page - 1) * size,
            where,
            orderBy:
              column === "name"
                ? direction === "asc"
                  ? [
                      asc(
                        sql`COALESCE(
                          NULLIF(regexp_replace(${categories.name}, '[^0-9]', '', 'g'), '')::INTEGER,
                          2147483647
                        )`,
                      ),
                      asc(categories.name),
                    ]
                  : [
                      desc(
                        sql`COALESCE(
                          NULLIF(regexp_replace(${categories.name}, '[^0-9]', '', 'g'), '')::INTEGER,
                          2147483647
                        )`,
                      ),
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
          DatabaseError: (error) => Effect.die(error),
          SchemaError: (error) => Effect.die(error),
        }),
      );
  });

  const create = Effect.fn("CategoryService.create")(function* (
    user: User,
    payload: CreateCategoryInput,
  ) {
    return yield* db
      .use(async (client) => {
        const [newCategory] = await client
          .insert(categories)
          .values({
            ...payload,
            path: `/${payload.name.toLowerCase().replace(/\s+/g, "-")}`,
          })
          .returning();

        return newCategory!;
      })
      .pipe(
        Effect.flatMap(Schema.decodeEffect(Category)),
        Effect.withSpan("CategoryService.create", { attributes: { user, payload } }),
        Effect.catchTags({
          DatabaseError: (error) => Effect.die(error),
          SchemaError: (error) => Effect.die(error),
        }),
      );
  });

  return {
    list,
    create,
  } satisfies CategoryServiceShape;
});

export const CategoryServiceLive = Layer.effect(CategoryService, makeCategoryService);
