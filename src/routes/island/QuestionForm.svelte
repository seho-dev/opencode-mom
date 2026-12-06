<script lang="ts">
import { X } from '@lucide/svelte';
import { Checkbox } from '$src/components/checkbox/index.js';
import { getI18n } from '$src/i18n/context.js';
import type { IslandAnswer, IslandQuestion, IslandQuestionField } from '$src/types/island.js';

let {
  question,
  busy,
  onanswer,
  onskip,
}: {
  question: IslandQuestion;
  busy: boolean;
  onanswer: (answer: IslandAnswer) => void;
  onskip: () => void;
} = $props();
const i18n = getI18n();
let answers = $state<IslandAnswer>({});
let custom = $state<Record<string, boolean>>({});
let customText = $state<Record<string, string>>({});
let invalid = $state(false);
const answerable = $derived(
  question.answerable && question.fields.every((field) => field.type === 'string' || field.type === 'multiselect'),
);
const fieldDisabled = $derived(busy || !answerable);

function choices(field: IslandQuestionField): string[] {
  const value = answers[field.key];

  return Array.isArray(value) ? value : [];
}

function toggle(field: IslandQuestionField, value: string, checked: boolean) {
  answers[field.key] = checked ? [...choices(field), value] : choices(field).filter((entry) => entry !== value);
}

function addCustom(field: IslandQuestionField) {
  const value = (customText[field.key] ?? '').trim();

  if (!value) return;

  answers[field.key] = [...new Set([...choices(field), value])];
  customText[field.key] = '';
}

function submit(event: SubmitEvent) {
  event.preventDefault();
  if (busy || !answerable) return;

  const result: IslandAnswer = {};

  for (const field of question.fields) {
    const value =
      field.type === 'multiselect'
        ? choices(field)
        : custom[field.key]
          ? (customText[field.key] ?? '')
          : typeof answers[field.key] === 'string'
            ? (answers[field.key] as string)
            : '';

    if (field.required && (Array.isArray(value) ? value.length === 0 : !value.trim())) {
      invalid = true;
      return;
    }

    result[field.key] = Array.isArray(value) ? [...value] : value;
  }

  invalid = false;
  onanswer(result);
}
</script>

<form onsubmit={submit} class="space-y-3">
  <h3 class="m-0 break-words text-[13px] font-semibold [overflow-wrap:anywhere]">{question.title}</h3>
  {#if !answerable}
    <p class="m-0 break-words text-xs leading-5 text-[#b6b6bd] [overflow-wrap:anywhere]">
      {i18n.t('island.questionReadOnly')}
    </p>
  {/if}
  {#each question.fields as field (field.key)}
    <fieldset disabled={fieldDisabled} class="m-0 min-w-0 space-y-2 border-0 p-0">
      <legend class="mb-1 break-words text-xs font-medium [overflow-wrap:anywhere]">
        {field.title ?? field.key}{field.required ? ` · ${i18n.t('island.required')}` : ''}
      </legend>
      {#if field.description}
        <p class="m-0 break-words text-xs leading-5 text-[#b6b6bd] [overflow-wrap:anywhere]">{field.description}</p>
      {/if}
      {#each field.options as option (option.value)}
        {@const inputId = `${question.id}-${field.key}-${option.value}`}
        {#if field.type === 'multiselect'}
          <div class="flex items-start gap-2 text-xs leading-5">
            <Checkbox
              id={inputId}
              class="mt-0.5 border-[#35353a] bg-[#18181b] text-black hover:border-[#d8b66e] hover:bg-[#222226] focus-visible:border-[#d8b66e] focus-visible:outline-[#d8b66e] focus-visible:shadow-none data-[state=checked]:border-[#d8b66e] data-[state=checked]:bg-[#d8b66e] data-[state=checked]:hover:border-[#e2c687] data-[state=checked]:hover:bg-[#e2c687]"
              disabled={fieldDisabled}
              checked={choices(field).includes(option.value)}
              onCheckedChange={(checked) => toggle(field, option.value, checked)}
            />
            <label
              for={inputId}
              class={`min-w-0 flex-1 break-words [overflow-wrap:anywhere] ${fieldDisabled ? 'cursor-default' : 'cursor-pointer'}`}
              >{option.label}
              {#if option.description}
                <span class="block text-[#b6b6bd]">{option.description}</span>
              {/if}</label
            >
          </div>
        {:else}
          <label for={inputId} class="flex cursor-pointer items-start gap-2 text-xs leading-5">
            <input
              id={inputId}
              type="radio"
              name={`${question.id}-${field.key}`}
              class="mt-1 shrink-0 accent-[#d8b66e]"
              checked={!custom[field.key] && answers[field.key] === option.value}
              onchange={() => { custom[field.key] = false; answers[field.key] = option.value; }}
            >
            <span class="min-w-0 flex-1 break-words [overflow-wrap:anywhere]"
              >{option.label}
              {#if option.description}
                <span class="block text-[#b6b6bd]">{option.description}</span>
              {/if}</span
            >
          </label>
        {/if}
      {/each}
      {#if field.custom}
        {#if field.type === 'string'}
          <label class="flex items-center gap-2 text-xs">
            <input
              type="radio"
              name={`${question.id}-${field.key}`}
              class="accent-[#d8b66e]"
              checked={custom[field.key] ?? false}
              onchange={() => { custom[field.key] = true; }}
            >
            {i18n.t('island.customAnswer')}
          </label>
        {/if}
        <div class="flex gap-2">
          <input
            type="text"
            aria-label={i18n.t('island.customFor', { field: field.title ?? field.key })}
            class="min-w-0 flex-1 rounded-lg border border-[#35353a] bg-[#18181b] px-2 py-1.5 text-xs"
            disabled={field.type === 'string' && !custom[field.key]}
            bind:value={customText[field.key]}
          >
          {#if field.type === 'multiselect'}
            <button
              type="button"
              class="rounded-lg border border-[#35353a] px-2 text-xs disabled:opacity-40"
              disabled={!customText[field.key]?.trim()}
              onclick={() => addCustom(field)}
            >
              {i18n.t('island.addAnswer')}
            </button>
          {/if}
        </div>
        {#if field.type === 'multiselect'}
          {#each choices(field).filter((value) => !field.options.some((option) => option.value === value)) as value (value)}
            <div
              class="flex items-center justify-between gap-2 rounded-lg border border-[#35353a] bg-[#18181b] px-2 py-1 text-xs leading-5"
            >
              <span class="min-w-0 flex-1 break-all">{value}</span>
              <button
                type="button"
                aria-label={i18n.t('island.removeAnswer', { value })}
                disabled={fieldDisabled}
                onclick={() => toggle(field, value, false)}
                class="inline-flex h-5 w-5 shrink-0 cursor-pointer items-center justify-center rounded text-[#b6b6bd] hover:bg-[#222226] hover:text-[#f0b3a9] focus-visible:outline focus-visible:outline-2 focus-visible:outline-[#d8b66e] disabled:cursor-default disabled:opacity-40"
              >
                <X size={12} aria-hidden="true" />
              </button>
            </div>
          {/each}
        {/if}
      {/if}
    </fieldset>
  {/each}
  {#if invalid}
    <p role="alert" class="m-0 text-xs text-[#f0b3a9]">{i18n.t('island.answerRequired')}</p>
  {/if}
  <div class="flex gap-2">
    {#if answerable}
      <button
        type="submit"
        disabled={busy}
        class="rounded-lg bg-[#e9e9ed] px-3 py-1.5 text-xs font-semibold text-black disabled:opacity-40"
      >
        {i18n.t('island.submitAnswer')}
      </button>
    {/if}
    <button
      type="button"
      disabled={busy}
      onclick={onskip}
      class="rounded-lg border border-[#35353a] px-3 py-1.5 text-xs disabled:opacity-40"
    >
      {i18n.t('island.skip')}
    </button>
  </div>
</form>
