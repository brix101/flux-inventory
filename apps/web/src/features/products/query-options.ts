import { ProductId, type SearchParams } from "@flux/contracts";
import { mutationOptions, queryOptions } from "@tanstack/react-query";

import { HttpApiService } from "~/lib/api-client";

export const productListQueryOptions = (params: SearchParams) =>
  queryOptions({
    queryKey: ["products", params],
    queryFn: HttpApiService.query("products", "list", { query: params }),
  });

export const productByIdQueryOptions = (id: string) =>
  queryOptions({
    queryKey: ["products", "getById", id],
    queryFn: HttpApiService.query("products", "getById", { params: { id: ProductId.make(id) } }),
  });

export const createProductMutationOptions = mutationOptions({
  mutationKey: ["products", "create"],
  mutationFn: HttpApiService.mutation("products", "create"),
});
