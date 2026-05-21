import { useAtom } from "@effect/atom-react";
import { CreateCategoryInput } from "@flux/contracts";
import { useForm } from "@tanstack/react-form";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import * as Schema from "effect/Schema";
import { CheckIcon } from "lucide-react";

import { AsyncSelect } from "~/components/react-select";
import { Button } from "~/components/ui/button";
import { Field, FieldError, FieldGroup, FieldLabel } from "~/components/ui/field";
import { Input } from "~/components/ui/input";
import {
  SheetContent,
  SheetHeader,
  SheetTitle,
  SheetDescription,
  SheetFooter,
  SheetClose,
  Sheet,
} from "~/components/ui/sheet";
import { Spinner } from "~/components/ui/spinner";
import { Textarea } from "~/components/ui/textarea";
import { useDebouncedAsyncCallback } from "~/hooks/use-debounce";

import { categoryCreateMutationOptions, categoryListQueryOptions, categorySheetAtom } from "..";
import { COLOR_GROUPS, PRESET_COLORS } from "../colors";

export function NewCategorySheet() {
  const [isOpen, setSheetOpen] = useAtom(categorySheetAtom);
  const queryClient = useQueryClient();

  const promiseOptions = useDebouncedAsyncCallback(async (inputValue: string) => {
    const response = await queryClient.fetchQuery(
      categoryListQueryOptions({
        page: 1,
        size: 20,
        sort: "name.asc",
        q: inputValue.trim() || "",
      }),
    );

    return response.items.map((category) => ({
      value: category.id,
      label: category.name,
    }));
  }, 300);

  const mutate = useMutation({
    ...categoryCreateMutationOptions,
    onMutate: async ({ payload: variables }) => {
      await queryClient.cancelQueries({ queryKey: ["categories"] });
      const previousCategories = queryClient.getQueriesData({ queryKey: ["categories"] });
      const tempId = "temp_" + crypto.randomUUID().replace(/-/g, "");
      const optimisticCategory = {
        ...variables,
        id: tempId,
        name: "Loading...",
      };
      queryClient.setQueriesData({ queryKey: ["categories"] }, (old: unknown) => {
        if (!old || typeof old !== "object") return old;
        const data = old as { items?: unknown[] };
        return { ...old, items: [optimisticCategory, ...(data.items || [])] };
      });
      return { previousCategories, tempId };
    },
    onSuccess: (data, _variables, context) => {
      queryClient.setQueriesData({ queryKey: ["categories"] }, (old: unknown) => {
        if (!old || typeof old !== "object") return old;
        const listData = old as { items?: unknown[] };
        return {
          ...old,
          items: listData.items?.map((item) => {
            const category = item as { id: unknown };
            return category.id == context.tempId ? data : item;
          }),
        };
      });
    },
    onError: (_err, _category, context) => {
      if (context?.previousCategories) {
        queryClient.setQueriesData({ queryKey: ["categories"] }, context.previousCategories);
      }
    },
  });

  const form = useForm({
    defaultValues: {
      name: "",
      description: "",
      color: PRESET_COLORS[0].value,
    } as CreateCategoryInput,
    validators: {
      onChange: Schema.toStandardSchemaV1(CreateCategoryInput),
    },
    onSubmit: async ({ value, formApi }) => {
      console.log(value);
      setSheetOpen(false);
      await mutate
        .mutateAsync({
          payload: value,
        })
        .then(() => {
          formApi.reset();
        });
    },
  });

  return (
    <Sheet open={isOpen} onOpenChange={setSheetOpen}>
      {/* <SheetTrigger render={<Button>New</Button>} /> */}
      <SheetContent
        render={
          <form
            id="category-form"
            onSubmit={(e) => {
              e.preventDefault();
              form.handleSubmit();
            }}
          />
        }
      >
        <SheetHeader>
          <SheetTitle>New Category</SheetTitle>
          <SheetDescription>
            Create a category to organize your products. Add a clear name, then save.
          </SheetDescription>
        </SheetHeader>

        <div className="grid flex-1 auto-rows-min gap-6 px-4">
          <FieldGroup>
            <form.Field
              name="name"
              children={(field) => {
                const isInvalid = field.state.meta.isTouched && !field.state.meta.isValid;
                return (
                  <Field data-invalid={isInvalid}>
                    <FieldLabel htmlFor={field.name}>Name</FieldLabel>
                    <Input
                      id={field.name}
                      placeholder="Enter category name"
                      value={field.state.value}
                      onChange={(e) => field.handleChange(e.target.value)}
                      aria-invalid={isInvalid}
                    />
                    {isInvalid && <FieldError errors={field.state.meta.errors} />}
                  </Field>
                );
              }}
            />
          </FieldGroup>
          <FieldGroup>
            <form.Field
              name="description"
              children={(field) => {
                const isInvalid = field.state.meta.isTouched && !field.state.meta.isValid;
                return (
                  <Field data-invalid={isInvalid}>
                    <FieldLabel htmlFor={field.name}>Description</FieldLabel>
                    <Textarea
                      id={field.name}
                      placeholder="Enter category description"
                      value={field.state.value}
                      onChange={(e) => field.handleChange(e.target.value)}
                      aria-invalid={isInvalid}
                    />
                    {isInvalid && <FieldError errors={field.state.meta.errors} />}
                  </Field>
                );
              }}
            />
          </FieldGroup>
          <FieldGroup>
            <form.Field
              name="parentId"
              children={(field) => {
                const isInvalid = field.state.meta.isTouched && !field.state.meta.isValid;
                console.log(field.state.value);
                return (
                  <Field data-invalid={isInvalid}>
                    <FieldLabel htmlFor={field.name}>Name</FieldLabel>
                    <AsyncSelect
                      cacheOptions
                      defaultOptions
                      loadOptions={promiseOptions}
                      placeholder="Select a category"
                      className="w-full"
                      onChange={(e) => field.handleChange(e.value)}
                      defaultValue={field.state.value}
                      aria-invalid={isInvalid}
                    />
                    {isInvalid && <FieldError errors={field.state.meta.errors} />}
                  </Field>
                );
              }}
            />
          </FieldGroup>
          <FieldGroup>
            <form.Field
              name="color"
              children={(field) => {
                const isInvalid = field.state.meta.isTouched && !field.state.meta.isValid;
                return (
                  <Field data-invalid={isInvalid}>
                    <FieldLabel htmlFor={field.name}>Color</FieldLabel>
                    <div className="space-y-3">
                      {COLOR_GROUPS.map((group) => (
                        <div key={group.name} className="space-y-2">
                          <p className="text-muted-foreground text-xs font-medium tracking-wide uppercase">
                            {group.name}
                          </p>
                          <div className="flex flex-wrap gap-2">
                            {group.colors.map((color) => (
                              <Button
                                key={color.value}
                                type="button"
                                size="icon-xs"
                                style={{
                                  backgroundColor: color.value,
                                  borderColor:
                                    field.state.value === color.value ? "black" : "transparent",
                                }}
                                onClick={() => field.handleChange(color.value)}
                                aria-invalid={isInvalid}
                                aria-label={color.label}
                                title={color.label}
                              >
                                {field.state.value === color.value && (
                                  <CheckIcon className="text-white" />
                                )}
                              </Button>
                            ))}
                          </div>
                        </div>
                      ))}
                    </div>
                    {isInvalid && <FieldError errors={field.state.meta.errors} />}
                  </Field>
                );
              }}
            />
          </FieldGroup>
        </div>
        <SheetFooter>
          <Field>
            <form.Subscribe selector={(state) => [state.canSubmit, state.isSubmitting]}>
              {([canSubmit, isSubmitting]) => (
                <Button type="submit" disabled={!canSubmit}>
                  {isSubmitting ? <Spinner /> : "Submit changes"}
                </Button>
              )}
            </form.Subscribe>
          </Field>
          <SheetClose render={<Button variant="outline">Close</Button>} />
        </SheetFooter>
      </SheetContent>
    </Sheet>
  );
}
