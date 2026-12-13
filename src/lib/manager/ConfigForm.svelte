<script lang="ts">
  import { tr } from "../i18n";
  import InfoHint from "../components/InfoHint.svelte";
  import { literal, renderList, replaceSpans, type Field, type Form, type ListItem } from "./configEditing";
  import type { ConfigFormat, ConfigValueKind } from "../generated/Config";
  let { source, model, format, onedit }: {
      source: string;
      model: Form;
      format: ConfigFormat;
      onedit: (text: string | null, message: string) => void;
  } = $props();
  let values = $state<Record<number, string>>({}), lists = $state<Record<number, ListItem[]>>({});
  let expanded = $state<Record<string, boolean>>({}), limits = $state<Record<string, number>>({});
  let listKinds = $state<Record<number, ConfigValueKind>>({});
  let sectionLimit = $state(50);
  const groups = $derived.by(() => {
      const result = new Map<string, {
          path: string[];
          fields: Field[];
          note: string;
      }>();
      const notes = new Map(model.sections.map(s => [JSON.stringify(s.path), s.comment]));
      for (const field of model.fields) {
          const path = field.path.slice(0, -1), id = JSON.stringify(path);
          if (!result.has(id))
              result.set(id, { path, fields: [], note: notes.get(id) ?? "" });
          result.get(id)!.fields.push(field);
      }
      for (const section of model.sections) {
          const id = JSON.stringify(section.path);
          if (section.comment && !result.has(id))
              result.set(id, { ...section, fields: [], note: section.comment });
      }
      return [...result.entries()];
  });
  function rows(field: Field): ListItem[] { return lists[field.scalar.start] ?? field.items!.map((a, i) => ({ original: i, kind: a.kind, value: a.value })); }
  const patches = new Map<number, {start:number; end:number; text:string}>();
  const issues = new Map<number, string>();
  function emit(field: Field) {
    const { start, end, kind, value } = field.scalar;
    try {
      const original = source.slice(start, end);
      const replacement = field.items
        ? renderList(source, field, lists[start], format)
        : values[start] === value ? original : literal(kind, values[start], format);
      if (replacement === original) patches.delete(start);
      else patches.set(start, { start, end, text: replacement });
      issues.delete(start);
    } catch (e) {
      issues.set(start, field.path.join(" › ") + "：" + (e instanceof Error ? e.message : String(e)));
    }
    if (issues.size) onedit(null, issues.values().next().value!);
    else onedit(replaceSpans(source, [...patches.values()]), "");
  }
  function setValue(field: Field, value: string) {
    values[field.scalar.start] = value;
    emit(field);
  }
  function changeRows(field: Field, items: ListItem[]) {
    lists[field.scalar.start] = items;
    emit(field);
  }
  function editRow(f: Field, i: number, v: string) { const r = rows(f).slice(); r[i] = { ...r[i], value: v }; changeRows(f, r); }
  function append(f: Field) {
      const r = rows(f), kind = r[0]?.kind ?? listKinds[f.scalar.start] ?? "string";
      changeRows(f, [...r, { original: null, kind, value: kind === "boolean" ? "false" : kind === "string" ? "" : "0" }]);
      limits["list" + f.scalar.start] = Math.floor(r.length / 25);
  }
</script>
{#snippet hint(text:string,label:string)}
  {#if text}<InfoHint {label} {text}/>{/if}
{/snippet}
{#each groups.slice(0,sectionLimit) as [key,g],n (key)}
  <section>
    <div class="section-heading">
      <button class="section-toggle file-label" aria-expanded={expanded[key]??n===0} onclick={()=>expanded[key]=!(expanded[key]??n===0)}><span aria-hidden="true">{(expanded[key]??n===0)?"▾":"▸"}</span> {g.path.join(" › ")||tr("configEditor.topLevelSettings")}</button>
      {@render hint(g.note,g.path.join("."))}
    </div>
    {#if expanded[key]??n===0}
      {#each g.fields.slice(0,limits[key]??40) as f (f.scalar.start)}
        {@const a=f.scalar}
        {@const label=f.path.at(-1)??""}
        <div class="setting">
          <div class="field-name"><span>{label}</span>{@render hint(f.comment,label)}</div>
          {#if f.items}
            {@const data=rows(f)}
            {@const lid="list"+a.start}
            {@const page=Math.min(limits[lid]??0,Math.max(0,Math.ceil(data.length/25)-1))}
            <div class="list">
              {#each data.slice(page*25,page*25+25) as row,offset}
                {@const i=page*25+offset}
                <div class="list-row">
                  {#if row.kind==="boolean"}<input type="checkbox" role="switch" aria-label={tr("configEditor.listEntry", { name: label, index: i+1 })} checked={row.value==="true"} onchange={(e)=>editRow(f,i,String(e.currentTarget.checked))}/>
                  {:else if row.kind==="string" && /[\r\n]/.test(row.value)}<textarea aria-label={tr("configEditor.listEntry", { name: label, index: i+1 })} value={row.value} oninput={(e)=>editRow(f,i,e.currentTarget.value)}></textarea>
                  {:else}<input aria-label={tr("configEditor.listEntry", { name: label, index: i+1 })} inputmode={row.kind==="string"?"text":"decimal"} value={row.value} oninput={(e)=>editRow(f,i,e.currentTarget.value)}/>{/if}
                  <button aria-label={tr("configEditor.deleteEntry", { name: label, index: i+1 })} onclick={()=>changeRows(f,data.filter((_,j)=>j!==i))}>{tr("common.delete")}</button>
                </div>
              {/each}
              {#if data.length>25}<div class="list-row"><button disabled={page===0} onclick={()=>limits[lid]=page-1}>{tr("common.previous")}</button><span>{page+1}/{Math.ceil(data.length/25)}</span><button disabled={(page+1)*25>=data.length} onclick={()=>limits[lid]=page+1}>{tr("common.next")}</button></div>{/if}
              <div class="list-row">
                {#if !data.length}<select aria-label={tr("configEditor.newItemType", { name: label })} bind:value={listKinds[a.start]}><option value="string">{tr("configEditor.string")}</option><option value="integer">{tr("configEditor.integer")}</option><option value="float">{tr("configEditor.decimal")}</option><option value="boolean">{tr("configEditor.boolean")}</option></select>{/if}
                <button onclick={()=>append(f)}>{tr("configEditor.addItem")}</button>
              </div>
            </div>
          {:else if !f.editable}<span class="muted">{tr("configEditor.editInTextMode")}</span>
          {:else if a.kind==="boolean"}<input type="checkbox" role="switch" aria-label={label} checked={(values[a.start]??a.value)==="true"} onchange={(e)=>setValue(f,String(e.currentTarget.checked))}/>
          {:else if a.kind==="string" && (a.value.includes("\n") || a.value.includes("\r"))}<textarea aria-label={label} value={values[a.start]??a.value} oninput={(e)=>setValue(f,e.currentTarget.value)}></textarea>
          {:else}<input aria-label={label} inputmode={a.kind==="string"?"text":"decimal"} value={values[a.start]??a.value} oninput={(e)=>setValue(f,e.currentTarget.value)}/>{/if}
        </div>
      {/each}
      {#if g.fields.length>(limits[key]??40)}<button onclick={()=>limits[key]=(limits[key]??40)+40}>{tr("configEditor.showMoreSettings")}</button>{/if}
    {/if}
  </section>
{:else}<p class="muted">{tr("configEditor.noVisualSettingsYetSwitchTo")}</p>{/each}
{#if groups.length>sectionLimit}<button onclick={()=>sectionLimit+=50}>{tr("configEditor.showMoreSections")}</button>{/if}
<style>
  section {border-bottom:1px solid var(--line);padding:3px 0}
  .section-heading,.field-name,.list-row {display:flex;align-items:center;gap:8px}
  .section-toggle {font-weight:650;text-align:left}
  .section-toggle {overflow-wrap:anywhere;min-height:30px}
  .section-toggle span {color:var(--muted)}
  .setting {display:grid;grid-template-columns:minmax(110px,1fr) minmax(130px,1fr);align-items:start;gap:12px;padding:8px 2px}
  .field-name {overflow-wrap:anywhere}
  .field-name span {min-width:0}
  .list {display:grid;gap:4px;min-width:0}
  .setting input,.setting textarea,.setting select,.setting button {border-radius:2px}
  .list-row input,.setting>input:not([type=checkbox]),.setting>textarea {width:100%;min-width:0}
  input[type=checkbox] {justify-self:start}
</style>
