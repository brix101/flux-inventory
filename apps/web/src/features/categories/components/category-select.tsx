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

const CategorySelect = React.memo(
  ({ onValueChange, defaultValue, isInvalid }: CategorySelectProps) => {
    const [searchValue, setSearchValue] = React.useState("");
    const [selectedCategory, setSelectedCategory] = React.useState<Category | null>(null);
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

    const trimmedSearchValue = React.useMemo(() => searchValue.trim(), [searchValue]);

    React.useEffect(() => {
      if (defaultValue && items.length > 0) {
        const found = items.find((item) => item.id === defaultValue);
        if (found && found.id !== selectedCategory?.id) {
          setSelectedCategory(found);
        }
      }
    }, [defaultValue, items, selectedCategory?.id]);

    const handleValueChange = React.useCallback(
      (nextSelectedValue: Category | null) => {
        setSearchValue("");
        setSelectedCategory(nextSelectedValue);
        onValueChange?.(nextSelectedValue);
      },
      [onValueChange],
    );

    const handleInputValueChange = React.useCallback(
      (nextSearchValue: string, { reason }: { reason: string }) => {
        if (nextSearchValue === "" || reason === "item-press") {
          return;
        }
        setSearchValue(nextSearchValue);
      },
      [],
    );

    const status = React.useMemo(() => {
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
    }, [isLoading, error, items.length, trimmedSearchValue]);

    const emptyMessage = React.useMemo(() => {
      if (trimmedSearchValue === "" || isLoading || items.length > 0 || error) {
        return null;
      }

      return "Try a different search term.";
    }, [trimmedSearchValue, isLoading, items.length, error]);

    const renderItem = React.useCallback(
      (category: Category) => (
        <ComboboxItem key={category.id} value={category}>
          {category.name}
        </ComboboxItem>
      ),
      [],
    );

    return (
      <Combobox
        items={items}
        value={selectedCategory}
        itemToStringLabel={(category: Category) => category.name}
        onValueChange={handleValueChange}
        onInputValueChange={handleInputValueChange}
      >
        <ComboboxInput
          aria-invalid={isInvalid}
          placeholder={isLoading ? "Loading..." : "Select a category"}
          disabled={isLoading}
        />
        <ComboboxContent>
          <ComboboxEmpty>{emptyMessage}</ComboboxEmpty>
          <ComboboxList>{renderItem}</ComboboxList>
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
    );
  },
);

export default CategorySelect;
