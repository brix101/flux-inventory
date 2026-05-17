import type { Category } from "@flux/contracts";

import { Combobox as BaseCombobox } from "@base-ui/react/combobox";
import { useQuery } from "@tanstack/react-query";
import React from "react";

import {
  Combobox,
  ComboboxContent,
  ComboboxEmpty,
  ComboboxInput,
  ComboboxItem,
  ComboboxList,
} from "~/components/ui/combobox";
import { Spinner } from "~/components/ui/spinner";
import { useDebounce } from "~/hooks/use-debounce";
import { cn } from "~/lib/utils";

import { categoryListQueryOptions } from "../query-options";

interface CategorySelectProps {
  isInvalid?: boolean;
  defaultValue?: string | null;
  onValueChange?: (category: Category | null) => void;
}

const CategorySelect = ({ onValueChange, defaultValue, isInvalid }: CategorySelectProps) => {
  const [searchValue, setSearchValue] = React.useState("");
  const debouncedSearchValue = useDebounce(searchValue, 300);

  const { data, isLoading, error } = useQuery(
    categoryListQueryOptions({
      page: 1,
      size: 10,
      sort: "name.asc",
      q: debouncedSearchValue ?? undefined,
    }),
  );
  const items = data?.items || [];

  const trimmedSearchValue = searchValue.trim();

  function getStatus() {
    if (isLoading) {
      return (
        <div className="flex items-center space-x-2">
          <Spinner /> Loading…
        </div>
      );
    }

    if (error) {
      return error.message || "An error occurred while fetching categories.";
    }

    if (items.length === 0) {
      return `No matches for "${trimmedSearchValue}".`;
    }

    return null;
  }

  function getEmptyMessage() {
    if (trimmedSearchValue === "" || isLoading || items.length > 0 || error) {
      return null;
    }

    return "Try a different search term.";
  }

  const status = getStatus();
  const emptyMessage = getEmptyMessage();
  const defaultCategory = items.find((item) => item.id === defaultValue) || null;

  return (
    <>
      <Combobox
        items={items}
        defaultValue={defaultCategory}
        // filter={null}
        itemToStringLabel={(category: Category) => category.name}
        onValueChange={(nextSelectedValue) => {
          setSearchValue("");
          if (onValueChange) {
            onValueChange(nextSelectedValue);
          }
        }}
        onInputValueChange={(nextSearchValue, { reason }) => {
          if (nextSearchValue === "") {
            return;
          }

          if (reason === "item-press") {
            return;
          }
          setSearchValue(nextSearchValue);
        }}
      >
        <ComboboxInput aria-invalid={isInvalid} placeholder="Select a category" />
        <ComboboxContent>
          <ComboboxEmpty>{emptyMessage}</ComboboxEmpty>
          <ComboboxList>
            {(category: Category) => (
              <ComboboxItem key={category.id} value={category}>
                {category.name}
              </ComboboxItem>
            )}
          </ComboboxList>
          <BaseCombobox.Status
            className={cn(
              "text-muted-foreground hidden w-full justify-center py-2 text-center text-sm",
              status ? "flex" : "hidden",
            )}
          >
            {status}
          </BaseCombobox.Status>
        </ComboboxContent>
      </Combobox>
    </>
  );
};

export default CategorySelect;
