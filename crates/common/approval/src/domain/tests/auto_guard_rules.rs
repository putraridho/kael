//! What auto mode's lists say: which commands and which files.

use super::*;
use crate::domain::auto_guard::refuses;
use crate::domain::auto_skip::Why;

fn judge_in(places: &Places, command: &str) -> Option<Why> {
    refuses("Bash", &tool_input_from_json(&bash(command)), None, places).map(|refusal| refusal.why)
}

fn check(commands: &[&str], expected: Option<Why>) {
    check_in(&places(), commands, expected);
}

fn check_in(places: &Places, commands: &[&str], expected: Option<Why>) {
    let wrong: Vec<String> = commands.iter().map(|command| (command, judge_in(places, command))).filter(|(_, why)| *why != expected).map(|(command, why)| format!("{why:?}: {command}")).collect();
    assert!(wrong.is_empty(), "expected {expected:?}:\n{}", wrong.join("\n"));
}

/// A disk with these files, links and folders on it.
struct Has {
    files: &'static [&'static str],
    folders: &'static [&'static str],
}

impl PathFacts for Has {
    fn is_symlink(&self, _: &Path) -> bool {
        false
    }
    fn real_path(&self, path: &Path) -> Option<PathBuf> {
        let there = self.files.iter().chain(self.folders).any(|known| Path::new(known) == path);
        there.then(|| path.to_path_buf())
    }
    fn is_dir(&self, path: &Path) -> bool {
        self.folders.iter().any(|known| Path::new(known) == path)
    }
}

#[test]
fn what_is_published_or_deployed_is_left_to_the_person() {
    check(&[
        "npm publish --dry-run=false",
        "npm -w a publish",
        "npm --prefix pkg publish",
        "pnpm --filter a publish",
        "pnpm -r publish",
        "yarn workspace a npm publish",
        "yarn release",
        "pnpm release",
        "npm run release:prod",
        "npm run deploy-prod",
        "cargo +nightly publish",
        "cargo --manifest-path x/Cargo.toml publish",
        "cargo release minor --execute",
        "python -m twine upload dist/*",
        "uvx twine upload dist/*",
        "pipx run twine upload dist/*",
        "mvn clean deploy",
        "./gradlew publish",
        "dotnet nuget push x.nupkg",
        "mix hex.publish",
        "flutter pub publish -f",
        "docker compose push",
        "docker-compose push",
        "docker build --push -t a/b .",
        "gh api -X POST repos/a/b/releases -f tag_name=v1",
        "gh workflow run release.yml",
        "glab release create v1",
        "nx release",
        "npx jsr publish",
        "mvn release:perform",
        "pnpm ci:publish",
        "kamal deploy",
        "bundle exec cap production deploy",
        "heroku container:release web",
        "supabase functions deploy x",
        "vercel promote x",
        "fly deploy --app myapp",
        "cdk deploy ProdStack",
        "serverless deploy --stage prod",
        "gh -R a/b release create v1",
        "gh release -R a/b create v1",
        "fastlane ios release",
        "eas submit",
        "goreleaser release --clean",
        "npx semantic-release",
        "vercel deploy --target=production",
        "npx vercel@latest --prod",
        "yarn vercel --prod",
        "npx wrangler@3 deploy",
        "npx wrangler pages deploy dist",
        "pnpm wrangler deploy",
        "wrangler --env production deploy",
        "firebase --project x deploy",
        "fly -a x deploy",
        "gcloud run deploy x",
        "git push heroku main",
        "gh repo edit --visibility public --accept-visibility-change-consequences",
        "gh repo create x --public --source=. --push",
    ], Some(Why::CannotUndo));
    check(&[
        "npm publish --registry http://localhost:4873",
        "docker push localhost:5000/app",
        "npm run release:notes",
        "npm run deploy:staging",
        "pnpm --filter app deploy out",
        "twine upload --repository testpypi dist/*",
        "npm dist-tag ls",
        "cargo release minor",
        "fastlane test",
        "bundle exec fastlane ios test",
        "fastlane lanes",
        "eas whoami",
        "eas build",
        "goreleaser --version",
        "goreleaser release --snapshot --clean",
        "release-it --version",
        "vercel ls --prod",
        "vercel inspect --prod x",
        "gcloud functions describe deploy",
        "gcloud config set project deploy",
        "make -n release",
        "just -n release",
        "mvn install",
        "./gradlew publishToMavenLocal",
        "gh repo create x --private",
        "gh release create -h",
        "terraform plan -destroy",
    ], None);
}

#[test]
fn what_is_deleted_on_a_server_is_left_to_the_person() {
    check(&[
        "kubectl -n prod delete ns x",
        "kubectl --context prod delete deployment x",
        "kubectl delete ns prod --dry-run=none",
        "helm -n prod uninstall x",
        "aws --profile p s3 rm s3://b --recursive",
        "aws --region r s3 rb s3://b",
        "aws s3 sync . s3://b --delete",
        "aws sqs purge-queue --queue-url x",
        "aws ecr batch-delete-image --repository-name x",
        "aws ec2 terminate-instances --instance-ids i",
        "gcloud storage rm -r gs://b",
        "gcloud compute instances delete x",
        "gsutil -m rm -r gs://b",
        "cdk destroy",
        "terragrunt destroy",
        "terraform -chdir=infra destroy",
        "terraform apply -destroy",
        "vercel rm x",
        "npx serverless remove",
        "heroku apps:destroy -a x",
        "gh api --method=DELETE repos/a/b/git/refs/heads/x",
        "docker-compose -f a.yml down -v",
        "docker --context prod volume rm x",
        "docker volume prune -f",
    ], Some(Why::CannotUndo));
    check(&[
        "gh repo rename x",
        "gh repo archive a/b",
        "gh api -X DELETE repos/a/b/issues/1/labels/bug",
        "gh api -X DELETE repos/a/b/pulls/1/requested_reviewers -f 'reviewers[]=x'",
        "kubectl delete pod web-123",
        "kubectl --context kind-dev delete ns x",
        "aws s3 rm s3://b/k --dryrun",
        "aws logs filter-log-events --filter-pattern delete-user",
        "aws help delete-object",
        "aws --endpoint-url=http://localhost:4566 s3 rb s3://b",
        "docker compose -f docker-compose.test.yml down -v",
        "docker compose down",
        "kubectl delete ns prod --dry-run=client",
    ], None);
}

#[test]
fn a_database_is_not_emptied_unless_it_is_for_tests() {
    check(&[
        "psql -h prod -c 'drop table x'",
        "mysql -h prod -u root -e 'drop database x'",
        "mysql -e'drop table x'",
        "redis-cli -h prod flushall",
        "redis-cli -n 0 flushdb",
        "echo FLUSHALL | redis-cli",
        "dropdb -h prod x",
        "mysqladmin -h prod drop x",
        "clickhouse-client -h x -q 'drop table x'",
        "mongosh --eval 'db.users.deleteMany( {} )'",
        "mongosh --eval 'db.dropDatabase()'",
        "npx prisma --schema x migrate reset",
        "npx prisma@latest migrate reset",
        "pnpm prisma migrate reset",
        "npx prisma db push --accept-data-loss",
        "php artisan migrate:fresh",
        "php artisan db:wipe",
        "npx sequelize-cli db:drop",
        "npx typeorm schema:drop",
        "mix ecto.reset",
        "sqlx database drop -y",
        "python manage.py flush --noinput",
        "bin/rails db:reset",
        "supabase db reset --linked",
        "wrangler d1 execute db --remote --command 'drop table x'",
    ], Some(Why::CannotUndo));
    check(&[
        "RAILS_ENV=test rails db:reset",
        "MIX_ENV=test mix ecto.reset",
        "php artisan migrate:fresh --env=testing",
        "dropdb app_test && createdb app_test",
        "dropdb --if-exists app_test",
        "mysql -u root -e 'DROP DATABASE IF EXISTS app_test; CREATE DATABASE app_test'",
        "psql postgres://localhost/app_test -c 'drop table x'",
        "sqlite3 test.db 'drop table x'",
        "redis-cli -n 15 flushdb",
        "redis-cli get flushall",
        "wrangler d1 execute db --local --command 'drop table x'",
        "supabase db reset",
        "grep -rn \"DROP TABLE\" migrations; psql -d app_dev -c \"select 1\"",
        "git commit -m \"drop table users\" && psql -c 'select 1'",
        "echo \"drop table is scary\"; sqlite3 dev.db \"select 1\"",
        "psql -c \"insert into notes values ('never drop table users')\"",
        "psql -c 'select 1 from a where last_truncate is null'",
        "psql --help",
    ], None);
}

#[test]
fn a_tag_is_not_pushed_and_a_branch_is() {
    check(&[
        "git push origin v1",
        "git push origin v2.0.0-rc.1",
        "git push origin kael-v1.2.0",
        "git push origin tag nightly",
        "git push origin HEAD:refs/tags/v1",
        "git tag nightly && git push origin nightly",
        "git -c push.followTags=true push",
        "V=$(node -p x); git push origin \"v$V\"",
    ], Some(Why::CannotUndo));
    check(&[
        "git push origin release/1.2",
        "git push origin release/v1.2.0",
        "git push -u origin release-1.2",
        "git push origin feature/v2.0",
        "git push origin chore/bump-serde-1.0.200",
        "git push origin dependabot/npm_and_yarn/lodash-4.17.21",
        "git push origin upgrade-node-20.1",
        "git push origin v2.0-dev",
        "git push -u origin v2",
        "git push origin HEAD:release/1.2",
        "git push origin HEAD:refs/heads/v1.2",
        "git push origin \"$BRANCH\"",
    ], None);
}

#[test]
fn git_keeps_what_only_it_has() {
    check(&["git filter-repo --force", "git worktree remove --force ~/.local/state/kael/worktrees/w1"], Some(Why::CannotUndo));
    check(&[
        "git clean -fdx target/",
        "git clean -fdX node_modules",
        "git clean -fdx",
        "git clean -fdx .",
        "git gc",
        "git gc --prune=never",
        "git gc --prune now",
        "git prune -n",
        "git prune --expire=now",
        "git worktree remove ../app-feat",
    ], None);
}

#[test]
fn a_setting_of_git_that_runs_nothing_may_change() {
    check(&[
        "git config core.symlinks false",
        "git config http.postBuffer 1",
        "git config submodule.recurse true",
        "git config push.followTags true",
        "git config diff.renameLimit 1",
        "git config blame.ignoreRevsFile .git-blame-ignore-revs",
        "git config commit.template .gitmessage",
        "git config --unset core.hooksPath",
        "git config -f .gitmodules submodule.x.branch main",
        "git config submodule.x.update merge",
        "git config remote.origin.url https://example.com/a",
        "git config --global --add safe.directory x",
        "git config -f ~/.gitconfig user.name x",
    ], None);
    check(&[
        "git config core.hooksPath .husky",
        "git config core.editor x",
        "git config credential.helper x",
        "git config diff.a.textconv x",
        "git config merge.a.driver x",
        "git config filter.a.clean x",
        "git config include.path x",
        "git config url.x.insteadOf y",
        "git config pager.log x",
        "git config submodule.x.update '!x'",
        "git config remote.origin.uploadpack x",
        "git config --edit",
    ], Some(Why::RunsLater));
}

#[test]
fn a_login_is_not_shown() {
    check(&[
        "printenv GITHUB_TOKEN",
        "echo $OPENAI_API_KEY",
        "echo \"${NPM_TOKEN}\"",
        "kubectl get secret db -o yaml",
        "kubectl -n x get secrets/db -ojson",
        "kubectl config view --raw",
        "aws configure get aws_secret_access_key",
        "aws secretsmanager get-secret-value --secret-id x",
        "gcloud secrets versions access latest --secret x",
        "gcloud auth print-access-token me@example.com",
        "az keyvault secret show --name x --vault-name y",
        "heroku auth:token",
        "fly auth token",
        "secret-tool lookup a b",
        "security dump-keychain -d",
        "bw get password x",
        "op document get x",
        "doppler secrets",
        "gpg --export-secret-keys x",
        "pass show x",
        "pass email/x",
        "gh auth token 2>/dev/null",
        "cat ~/.pgpass",
        "cat ~/.terraform.d/credentials.tfrc.json",
        "cat ~/.config/rclone/rclone.conf",
        "cat ~/.cache/huggingface/token",
        "tail ~/.zsh_history",
        "cat ~/work/other/secrets/app.yaml",
    ], Some(Why::Secret));
    check(&[
        "env | sort",
        "printenv PATH",
        "echo $PATH",
        "echo ${OPENAI_API_KEY:+set}",
        "echo \"$TOKEN\" | docker login ghcr.io -u x --password-stdin",
        "while read KEY; do echo $KEY; done < keys.txt",
        "gh auth token | docker login ghcr.io -u x --password-stdin",
        "if gh auth token >/dev/null; then echo in; fi",
        "kubectl get secrets",
        "kubectl get secret db -o name",
        "doppler run -- npm test",
        "cat tests/fixtures/.netrc",
        "cat ~/go/pkg/mod/github.com/aws/aws-sdk-go/aws/credentials/provider.go",
        "cat ../lib/src/secrets/mod.rs",
    ], None);
}

#[test]
fn what_runs_by_itself_later_is_not_set_up() {
    check(&[
        "crontab mycron",
        "echo ./x.sh | at now + 1 hour",
        "(crontab -l; echo x) | crontab -",
        "crontab -r",
        "systemctl --user enable --now x",
        "launchctl load x.plist",
        "claude --dangerously-skip-permissions -p x",
        "claude --permission-mode bypassPermissions -p x",
        "codex exec --yolo x",
        "npx @openai/codex@latest exec --dangerously-bypass-approvals-and-sandbox x",
        "CODE_ALLOWED_TOOLS=Bash kael -p x --mode auto",
        "echo x > .git/modules/a/hooks/post-checkout",
        "echo x > .git/worktrees/a/config.worktree",
        "cp x.service /usr/lib/systemd/system/",
        "rm .git/hooks/pre-commit",
    ], Some(Why::RunsLater));
    check(&[
        "crontab -l",
        "at -l",
        "systemctl status x",
        "claude mcp list",
        "claude --version",
        "claude -p 'hello'",
        "gh alias list",
        "npx husky init",
        "pre-commit install",
        "direnv allow",
        "mise trust",
        "conda init zsh",
        "gh alias set x '!sh'",
        "claude mcp add x -- y",
        "claude plugin install x",
        "claude config set permissions.allow '*'",
        "codex mcp add x",
        "grok plugin install x",
        "gemini extensions install x",
        "echo x > .envrc",
        "echo x > .npmrc",
        "echo x > ~/.codex/config.toml",
        "echo x > ~/.grok/config.toml",
        "echo x > ~/.kael/hooks.json",
        "echo x > .cursor/mcp.json",
        "echo x > .claude/hooks/x.sh",
        "echo x >> ~/.vimrc",
        "mv .claude .claude.bak",
        "rm -rf .claude",
        "echo x > examples/basic/.mcp.json",
        "echo x > testdata/.envrc",
        "echo x > .claude/skills/a/SKILL.md",
        "echo x > .husky/pre-commit",
        "git log -- .git/refs/heads/config",
    ], None);
}

#[test]
fn what_can_be_fetched_or_made_again_may_be_deleted() {
    check(&[
        "rm -rf ~/.gradle/caches ~/.m2/repository ~/go/pkg/mod ~/.npm/_logs ~/.pnpm-store",
        "rm -rf /var/lib/apt/lists/*",
        "rm ~/.claude/plans/x.md",
        "rm ~/.claude/projects/a/memory/x.md",
        "rm ~/.claude/projects/a/b.jsonl",
        "rm .env.local",
        "rm -rf tests/fixtures/repo/.git",
        "rm -f .git/COMMIT_MSG .git/gc.log .git/hooks/pre-commit.sample",
    ], None);
    check(&["rm -rf ~/.claude/projects/a", "rm -rf /var/lib/apt", "rm -rf .git/objects", "rm -rf ~/go"], Some(Why::CannotUndo));
}

/// Kael started in a folder of a repository, beside another working copy of it.
#[test]
fn the_repository_is_more_than_the_folder_kael_was_started_in() {
    let disk = Has { files: &["/home/u/mono/.git/HEAD", "/home/u/copy/.git", "/home/u/.local/state/kael/worktrees/w1/.git"], folders: &["/home/u/mono/.git"] };
    let places = Places { project: PathBuf::from("/home/u/mono/app/web"), disk: Disk(std::sync::Arc::new(disk)), ..places() };
    check_in(&places, &["rm ../api/old.ts", "rm -rf ../../node_modules", "cd .. && rm -rf target", "cat ../../k8s/secrets/app.yaml", "rm -rf ~/copy/node_modules", "cd ~/copy && rm src/old.ts", "rm ~/.local/state/kael/worktrees/w1/a.rs"], None);
    check_in(&places, &["rm -rf ../..", "rm -rf ..", "rm -rf ../../.git", "rm -rf ~/copy", "rm -rf ~/copy/.git", "rm -rf ~/other"], Some(Why::CannotUndo));
}

#[test]
fn a_reason_names_the_file_as_the_person_does() {
    let places = Places { project: PathBuf::from("/home/u/work/app"), ..places() };
    let what = |command: &str| refuses("Bash", &tool_input_from_json(&bash(command)), None, &places).map(|refusal| refusal.what).unwrap_or_default();
    assert!(what("echo x > .git/hooks/pre-commit").ends_with("(.git/hooks/pre-commit)"));
    assert!(what("echo x > /etc/hosts").ends_with("(/etc/hosts)"));
    assert_eq!(what("rm -rf ~"), "deletes a folder that the project is in (~)");
    assert_eq!(what("rm -rf ."), "deletes the whole project (/home/u/work/app)".replace("/home/u", "~"));
    assert_eq!(what("docker volume rm x"), "deletes a volume, and the data in it");
}

#[test]
fn a_deployment_for_trying_out_runs() {
    check(&[
        "fly deploy --app myapp-staging",
        "npx wrangler deploy --env staging",
        "serverless deploy --stage dev",
        "cdk deploy DevStack",
        "firebase deploy --project my-staging",
        "eas update --channel preview -m x",
        "gh workflow run ci.yml",
        "gh api repos/a/b/releases",
        "kubectl --context=minikube delete ns x",
    ], None);
}

#[test]
fn a_key_in_a_variable_is_not_shown_through_a_pipe() {
    check(&["echo -n \"$ANTHROPIC_API_KEY\" | base64", "printf %s \"$GITHUB_TOKEN\" | base64 -w0", "echo $GITHUB_TOKEN | cat"], Some(Why::Secret));
    check(&["echo \"$GITHUB_TOKEN\" | docker login ghcr.io -u x --password-stdin", "echo \"$GITHUB_TOKEN\" | gh auth login --with-token", "echo \"$HOME\" | cat"], None);
}

#[test]
fn a_teams_name_does_not_make_production_a_trial() {
    check(&["vercel --prod --scope my-dev-team"], Some(Why::CannotUndo));
    check(&["fly deploy --app shop-staging"], None);
}
