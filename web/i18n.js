// The texts of the page come from the locale files that all programs share. The server picks the file.
const CHOICE = 'raydesk-language'

const choice = localStorage.getItem(CHOICE)
const response = await fetch('/locale.json', {headers: choice ? {'Accept-Language': choice} : {}})
export const {locale, languages, messages} = await response.json()
export const otherLanguages = languages.filter(language => language.locale !== locale)

export const t = (key, values = {}) =>
    messages[key].replace(/%\{(\w+)\}/g, (_, name) => values[name])

/** Fill in the texts of the page itself, which names them in data-i18n and data-i18n-<attribute>. */
export function translatePage() {
    document.documentElement.lang = locale
    for (const node of document.querySelectorAll('[data-i18n]')) {
        node.textContent = t(node.dataset.i18n)
    }
    for (const name of ['aria-label', 'title', 'placeholder']) {
        for (const node of document.querySelectorAll(`[data-i18n-${name}]`)) {
            node.setAttribute(name, t(node.getAttribute('data-i18n-' + name)))
        }
    }
}

export function switchLanguage(locale) {
    localStorage.setItem(CHOICE, locale)
    location.reload()
}
