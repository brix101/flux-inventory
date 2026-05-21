import type { Category } from "@flux/contracts";

import { useQueryClient } from "@tanstack/react-query";
import React from "react";

import { AsyncSelect } from "~/components/react-select";
import { useDebouncedAsyncCallback } from "~/hooks/use-debounce";

import { categoryListQueryOptions } from "../query-options";

interface CategoryOption {
  readonly value: string;
  readonly label: string;
  readonly category: Category;
}

type CategorySelectBaseProps = Omit<
  React.ComponentProps<typeof AsyncSelect>,
  "cacheOptions" | "defaultOptions" | "loadOptions"
>;

function CategorySelect({ ...props }: CategorySelectBaseProps) {
  const queryClient = useQueryClient();

  const loadOptions = useDebouncedAsyncCallback(async (inputValue: string) => {
    const response = await queryClient.fetchQuery(
      categoryListQueryOptions({
        page: 1,
        size: 20,
        sort: "name.asc",
        q: inputValue.trim() || undefined,
      }),
    );

    return response.items.map(
      (category: Category): CategoryOption => ({
        value: category.id,
        label: category.name,
        category,
      }),
    );
  }, 300);

  return <AsyncSelect cacheOptions defaultOptions loadOptions={loadOptions} {...props} />;
}

export default CategorySelect;
