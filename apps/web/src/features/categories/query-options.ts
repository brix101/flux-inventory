import type { SearchParams } from "@flux/contracts";

import { mutationOptions, queryOptions } from "@tanstack/react-query";

import { HttpApiService } from "~/lib/api-client";

export const categoryListQueryOptions = (params: SearchParams) =>
  queryOptions({
    queryKey: ["categories", params],
    queryFn: HttpApiService.query("categories", "list", { query: params }),
  });

export const categoryCreateMutationOptions = mutationOptions({
  mutationKey: ["categories", "create"],
  mutationFn: HttpApiService.mutation("categories", "create"),
});
