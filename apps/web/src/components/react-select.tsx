import { forwardRef } from "react";
import ReactSelect, { type Props as ReactSelectProps, type GroupBase } from "react-select";
import AsyncReactSelect, { type AsyncProps } from "react-select/async";

import { cn } from "~/lib/utils";

const menuPortalTarget = typeof document !== "undefined" ? document.body : undefined;

export type MultiSelectProps<
  Option,
  IsMulti extends boolean = true,
  Group extends GroupBase<Option> = GroupBase<Option>,
> = Omit<ReactSelectProps<Option, IsMulti, Group>, "theme" | "classNames"> & {
  error?: boolean;
};

export type SingleSelectProps<
  Option,
  IsMulti extends boolean = false,
  Group extends GroupBase<Option> = GroupBase<Option>,
> = Omit<ReactSelectProps<Option, IsMulti, Group>, "theme" | "classNames"> & {
  error?: boolean;
  "aria-invalid"?: boolean;
};

export type AsyncSelectProps<
  Option,
  IsMulti extends boolean = false,
  Group extends GroupBase<Option> = GroupBase<Option>,
> = Omit<AsyncProps<Option, IsMulti, Group>, "theme" | "classNames"> & {
  error?: boolean;
  "aria-invalid"?: boolean;
};

export const MultiSelect = forwardRef<any, MultiSelectProps<any>>(
  ({ className, error, ...props }, ref) => {
    return (
      <ReactSelect
        ref={ref}
        isMulti
        unstyled
        closeMenuOnSelect={false}
        menuPortalTarget={menuPortalTarget}
        menuPosition="fixed"
        className={className}
        classNames={{
          control: ({ isFocused }) =>
            cn(
              "border-input bg-input flex !min-h-0 w-[255px] rounded-md border px-3 py-[3px] text-sm shadow-sm transition-colors",
              "placeholder:text-muted-foreground focus-visible:outline-none",
              "disabled:cursor-not-allowed disabled:opacity-50",
              isFocused && "ring-ring ring-1",
              error && "border-destructive ring-destructive",
            ),
          placeholder: () => "text-muted-foreground",
          input: () => "text-sm",
          menu: () => "mt-2 rounded-md border bg-popover text-popover-foreground shadow-md py-1",
          menuList: () => "text-sm",
          option: ({ isFocused, isSelected }) =>
            cn(
              "relative flex cursor-default items-center rounded-sm px-2 py-1.5 transition-colors outline-none select-none",
              isSelected && "bg-primary text-primary-foreground",
              isFocused && !isSelected && "bg-accent text-accent-foreground",
              !isFocused &&
                !isSelected &&
                "text-popover-foreground hover:bg-accent hover:text-accent-foreground",
            ),
          multiValue: () => "inline-flex items-center bg-secondary text-secondary-foreground mr-1",
          multiValueLabel: () => "px-2 text-xs leading-none",
          multiValueRemove: () =>
            cn(
              "flex items-center justify-center p-1",
              "hover:bg-destructive hover:text-destructive-foreground",
            ),
          valueContainer: () => "gap-1 flex flex-wrap items-center",
          clearIndicator: () => "p-1 text-muted-foreground hover:text-foreground",
          dropdownIndicator: () => "p-1 text-muted-foreground hover:text-foreground",
          indicatorSeparator: () => "bg-input mx-2 my-2 w-[1px]",
          noOptionsMessage: () => "text-muted-foreground p-2 text-sm",
          menuPortal: () => "z-50",
        }}
        {...props}
      />
    );
  },
);

MultiSelect.displayName = "MultiSelect";

export const SingleSelect = forwardRef<any, SingleSelectProps<any>>(
  ({ className, error, "aria-invalid": isAriaInvalid, ...props }, ref) => {
    return (
      <ReactSelect
        ref={ref}
        unstyled
        menuPortalTarget={menuPortalTarget}
        menuPosition="fixed"
        className={className}
        classNames={{
          control: ({ isFocused }) =>
            cn(
              "border-input bg-input flex !min-h-0 w-[255px] rounded-md border px-3 py-[3px] text-sm shadow-sm transition-colors",
              "placeholder:text-muted-foreground focus-visible:outline-none",
              "disabled:cursor-not-allowed disabled:opacity-50",
              isFocused && "ring-ring ring-1",
              error && "border-destructive ring-destructive",
              isAriaInvalid && "ring-3",
            ),
          placeholder: () => "text-muted-foreground",
          input: () => "text-sm",
          menu: () => "mt-2 rounded-md border bg-popover text-popover-foreground shadow-md py-1",
          menuList: () => "text-sm",
          option: ({ isFocused, isSelected }) =>
            cn(
              "relative flex cursor-default items-center rounded-sm px-2 py-1.5 transition-colors outline-none select-none",
              isSelected && "bg-primary text-primary-foreground",
              isFocused && !isSelected && "bg-accent text-accent-foreground",
              !isFocused &&
                !isSelected &&
                "text-popover-foreground hover:bg-accent hover:text-accent-foreground",
            ),
          singleValue: () => "text-foreground",
          valueContainer: () => "gap-1 flex items-center",
          clearIndicator: () => "p-1 text-muted-foreground hover:text-foreground",
          dropdownIndicator: () => "p-1 text-muted-foreground hover:text-foreground",
          indicatorSeparator: () => "bg-input mx-2 my-2 w-[1px]",
          noOptionsMessage: () => "text-muted-foreground p-2 text-sm",
          menuPortal: () => "z-50",
        }}
        {...props}
      />
    );
  },
);

SingleSelect.displayName = "SingleSelect";

export const AsyncSelect = forwardRef<any, AsyncSelectProps<any>>(
  ({ className, error, "aria-invalid": isAriaInvalid, ...props }, ref) => {
    return (
      <AsyncReactSelect
        ref={ref}
        unstyled
        menuPortalTarget={menuPortalTarget}
        menuPosition="fixed"
        className={className}
        classNames={{
          control: ({ isFocused }) =>
            cn(
              "border-input bg-input/25 hover:bg-input/50 flex !min-h-0 w-full rounded-md border px-3 py-[1px] text-sm shadow-sm transition-colors",
              "placeholder:text-muted-foreground focus-visible:outline-none",
              "disabled:cursor-not-allowed disabled:opacity-50",
              isFocused && "ring-ring ring-1",
              error && "border-destructive ring-destructive",
              isAriaInvalid && "ring-3",
            ),
          placeholder: () => "text-muted-foreground",
          input: () => "text-sm",
          menu: () => "mt-2 rounded-md border bg-popover text-popover-foreground shadow-md",
          menuList: () => "text-sm",
          option: ({ isFocused, isSelected }) =>
            cn(
              "relative flex cursor-default items-center rounded-sm px-2 py-1.5 capitalize transition-colors outline-none select-none",
              isSelected && "bg-primary text-primary-foreground",
              isFocused && !isSelected && "bg-accent text-accent-foreground",
              !isFocused &&
                !isSelected &&
                "text-popover-foreground hover:bg-accent hover:text-accent-foreground",
            ),
          singleValue: () => "text-foreground",
          multiValue: () => "inline-flex items-center bg-secondary text-secondary-foreground mr-1",
          multiValueLabel: () => "px-2 text-xs leading-none",
          multiValueRemove: () =>
            cn(
              "flex items-center justify-center p-1",
              "hover:bg-destructive hover:text-destructive-foreground",
            ),
          valueContainer: () => "gap-1 flex flex-wrap items-center",
          clearIndicator: () => "p-1 text-muted-foreground hover:text-foreground",
          dropdownIndicator: () => "p-1 text-muted-foreground hover:text-foreground",
          indicatorSeparator: () => "bg-input mx-2 my-2 w-[1px]",
          noOptionsMessage: () => "text-muted-foreground p-2 text-sm",
          // menuPortal: () => "z-50",
        }}
        {...props}
      />
    );
  },
);

AsyncSelect.displayName = "AsyncSelect";
