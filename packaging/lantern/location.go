package main

import (
	"sort"
	"strings"
)

// Pure location-selection logic for the Lantern sidecar, kept free of
// Radiance imports so it can be unit-tested on its own. main.go maps
// Radiance servers onto serverInfo and applies the result.
//
// The user picks a country, never a server tag: Lantern decides which
// servers this user gets and the list can change between runs, so a
// stored tag could vanish while the country usually survives.

type serverInfo struct {
	Tag         string
	CountryCode string
	Country     string
	City        string
}

// locationEntry is one row of locations.json, the cache Duru reads to
// build the country picker. It deliberately carries no server tag or
// address.
type locationEntry struct {
	CountryCode string   `json:"country_code"`
	Country     string   `json:"country,omitempty"`
	Cities      []string `json:"cities,omitempty"`
}

// normalizeCountry validates a user-supplied country selection: empty
// means Smart Location, otherwise a two-letter ISO code.
func normalizeCountry(raw string) (string, bool) {
	code := strings.ToUpper(strings.TrimSpace(raw))
	if code == "" {
		return "", true
	}
	if len(code) != 2 {
		return "", false
	}
	for _, c := range code {
		if c < 'A' || c > 'Z' {
			return "", false
		}
	}
	return code, true
}

// serverCountryCode returns the ISO code for a server. Radiance fills
// CountryCode; older configs only carry Country, which is sometimes
// the code itself and sometimes a full name.
func serverCountryCode(s serverInfo) string {
	if code, ok := normalizeCountry(s.CountryCode); ok && code != "" {
		return code
	}
	if code, ok := normalizeCountry(s.Country); ok {
		return code
	}
	return ""
}

// pickTag returns the tag to connect with for the chosen country, or
// "" (Smart Location) when no country is chosen or none of the
// currently offered servers is in it. The choice is deterministic:
// city, then tag.
func pickTag(servers []serverInfo, country string) string {
	if country == "" {
		return ""
	}
	var matches []serverInfo
	for _, s := range servers {
		if s.Tag != "" && serverCountryCode(s) == country {
			matches = append(matches, s)
		}
	}
	if len(matches) == 0 {
		return ""
	}
	sort.Slice(matches, func(i, j int) bool {
		if matches[i].City != matches[j].City {
			return matches[i].City < matches[j].City
		}
		return matches[i].Tag < matches[j].Tag
	})
	return matches[0].Tag
}

// locationEntries folds the offered servers into one entry per
// country, sorted by country code, for the UI picker cache.
func locationEntries(servers []serverInfo) []locationEntry {
	byCode := map[string]*locationEntry{}
	for _, s := range servers {
		code := serverCountryCode(s)
		if code == "" || s.Tag == "" {
			continue
		}
		entry, ok := byCode[code]
		if !ok {
			entry = &locationEntry{CountryCode: code}
			byCode[code] = entry
		}
		if entry.Country == "" && len(s.Country) > 2 {
			entry.Country = s.Country
		}
		if city := strings.TrimSpace(s.City); city != "" {
			found := false
			for _, existing := range entry.Cities {
				if existing == city {
					found = true
					break
				}
			}
			if !found {
				entry.Cities = append(entry.Cities, city)
			}
		}
	}
	entries := make([]locationEntry, 0, len(byCode))
	for _, entry := range byCode {
		sort.Strings(entry.Cities)
		entries = append(entries, *entry)
	}
	sort.Slice(entries, func(i, j int) bool {
		return entries[i].CountryCode < entries[j].CountryCode
	})
	return entries
}
