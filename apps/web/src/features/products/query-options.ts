import type { SearchParams } from "@flux/contracts";

import { mutationOptions, queryOptions } from "@tanstack/react-query";

import { HttpApiService } from "~/lib/api-client";

export const productListQueryOptions = (params: SearchParams) =>
  queryOptions({
    queryKey: ["products", params],
    queryFn: async () => HttpApiService.query("products", "list", { query: params }),
  });

export const createProductMutationOptions = mutationOptions({
  mutationKey: ["products", "create"],
  mutationFn: HttpApiService.mutation("products", "create"),
});
