package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"time"
)

// ErrRuleNotFound is returned when a requested rule number does not exist in a guild.
var ErrRuleNotFound = errors.New("rule not found")

// Rule represents a numbered server rule stored in SQLite.
type Rule struct {
	GuildID    string
	Number     int
	Text       string
	CreatedAt  time.Time
}

// RuleRepo persists and retrieves numbered server rules.
type RuleRepo struct {
	db *sql.DB
}

// NewRuleRepo creates a RuleRepo backed by the given SQLite database.
func NewRuleRepo(db *sql.DB) *RuleRepo {
	return &RuleRepo{db: db}
}

// AddAuto appends a rule using MAX(rule_number)+1 atomically inside a transaction.
func (r *RuleRepo) AddAuto(ctx context.Context, guildID, text string) (Rule, error) {
	if r == nil || r.db == nil {
		return Rule{}, errors.New("rule repo add: db is nil")
	}
	if guildID == "" || text == "" {
		return Rule{}, errors.New("rule repo add: guild_id and text are required")
	}

	tx, err := r.db.BeginTx(ctx, nil)
	if err != nil {
		return Rule{}, fmt.Errorf("rule repo add begin tx: %w", err)
	}
	defer func() { _ = tx.Rollback() }()

	var nextNum int
	if err := tx.QueryRowContext(
		ctx,
		`SELECT COALESCE(MAX(rule_number), 0) + 1 FROM rules WHERE guild_id = ?`,
		guildID,
	).Scan(&nextNum); err != nil {
		return Rule{}, fmt.Errorf("rule repo add: %w", err)
	}

	const insertQuery = `
		INSERT INTO rules (guild_id, rule_number, text)
		VALUES (?, ?, ?)
		ON CONFLICT(guild_id, rule_number) DO UPDATE SET
			text = excluded.text
	`
	if _, err := tx.ExecContext(ctx, insertQuery, guildID, nextNum, text); err != nil {
		return Rule{}, fmt.Errorf("rule repo add insert: %w", err)
	}

	var rule Rule
	if err := tx.QueryRowContext(
		ctx,
		`SELECT guild_id, rule_number, text, created_at FROM rules WHERE guild_id = ? AND rule_number = ?`,
		guildID, nextNum,
	).Scan(&rule.GuildID, &rule.Number, &rule.Text, &rule.CreatedAt); err != nil {
		return Rule{}, fmt.Errorf("rule repo add select: %w", err)
	}

	if err := tx.Commit(); err != nil {
		return Rule{}, fmt.Errorf("rule repo add commit: %w", err)
	}
	return rule, nil
}

// Set inserts or replaces the rule at the given 1-based ruleNumber.
func (r *RuleRepo) Set(ctx context.Context, guildID string, ruleNumber int, text string) (Rule, error) {
	if r == nil || r.db == nil {
		return Rule{}, errors.New("rule repo set: db is nil")
	}
	if guildID == "" || ruleNumber < 1 || text == "" {
		return Rule{}, errors.New("rule repo set: guild_id, rule_number >= 1, and text are required")
	}

	const query = `
		INSERT INTO rules (guild_id, rule_number, text)
		VALUES (?, ?, ?)
		ON CONFLICT(guild_id, rule_number) DO UPDATE SET
			text = excluded.text
	`
	if _, err := r.db.ExecContext(ctx, query, guildID, ruleNumber, text); err != nil {
		return Rule{}, fmt.Errorf("rule repo set: %w", err)
	}

	return r.Get(ctx, guildID, ruleNumber)
}

// Get retrieves a single rule by guildID and ruleNumber, returning ErrRuleNotFound if absent.
func (r *RuleRepo) Get(ctx context.Context, guildID string, ruleNumber int) (Rule, error) {
	if r == nil || r.db == nil {
		return Rule{}, errors.New("rule repo get: db is nil")
	}
	if guildID == "" || ruleNumber < 1 {
		return Rule{}, errors.New("rule repo get: guild_id and rule_number >= 1 are required")
	}

	const query = `
		SELECT guild_id, rule_number, text, created_at
		FROM rules
		WHERE guild_id = ? AND rule_number = ?
	`
	var rule Rule
	err := r.db.QueryRowContext(ctx, query, guildID, ruleNumber).Scan(
		&rule.GuildID,
		&rule.Number,
		&rule.Text,
		&rule.CreatedAt,
	)
	if errors.Is(err, sql.ErrNoRows) {
		return Rule{}, ErrRuleNotFound
	}
	if err != nil {
		return Rule{}, fmt.Errorf("rule repo get: %w", err)
	}
	return rule, nil
}

// Remove deletes a rule by guildID and ruleNumber, returning ErrRuleNotFound if absent.
func (r *RuleRepo) Remove(ctx context.Context, guildID string, ruleNumber int) error {
	if r == nil || r.db == nil {
		return errors.New("rule repo remove: db is nil")
	}
	if guildID == "" || ruleNumber < 1 {
		return errors.New("rule repo remove: guild_id and rule_number >= 1 are required")
	}

	res, err := r.db.ExecContext(ctx, `DELETE FROM rules WHERE guild_id = ? AND rule_number = ?`, guildID, ruleNumber)
	if err != nil {
		return fmt.Errorf("rule repo remove: %w", err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return fmt.Errorf("rule repo remove: %w", err)
	}
	if n == 0 {
		return ErrRuleNotFound
	}
	return nil
}

// List returns all rules for guildID ordered by rule_number ascending.
func (r *RuleRepo) List(ctx context.Context, guildID string) ([]Rule, error) {
	if r == nil || r.db == nil {
		return nil, errors.New("rule repo list: db is nil")
	}
	if guildID == "" {
		return nil, errors.New("rule repo list: guild_id is required")
	}

	const query = `
		SELECT guild_id, rule_number, text, created_at
		FROM rules
		WHERE guild_id = ?
		ORDER BY rule_number ASC
	`
	rows, err := r.db.QueryContext(ctx, query, guildID)
	if err != nil {
		return nil, fmt.Errorf("rule repo list: %w", err)
	}
	defer rows.Close()

	var out []Rule
	for rows.Next() {
		var rule Rule
		if err := rows.Scan(&rule.GuildID, &rule.Number, &rule.Text, &rule.CreatedAt); err != nil {
			return nil, fmt.Errorf("rule repo list: %w", err)
		}
		out = append(out, rule)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("rule repo list: %w", err)
	}
	return out, nil
}
